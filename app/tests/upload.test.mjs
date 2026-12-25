// SPDX-License-Identifier: AGPL-3.0-only
// The upload tool (task 2.78, ADR 0151) against a made-up world: a ledger
// that takes and refuses works, a service that checks them, hosts, and a
// store that outlives the app. What the module, the pallet and the service
// do themselves is tested where they are (crates/capita-market,
// capita-goods-wasm, pallets/works, services/works).
import { test } from "node:test";
import assert from "node:assert/strict";
import { createHash } from "node:crypto";
import { existsSync, readFileSync } from "node:fs";
import { RULES } from "../features/market/rules.js";
import { market } from "../features/market/market.js";
import { goods, run } from "../features/market/goods.js";
import { MAX_WORK, priceAt, titleOf, worksAt } from "../features/market/upload.js";
import * as M from "../chain/market.js";
import { concat, fromHex, hex } from "../chain/keys.js";

const ME = "0a".repeat(32), OTHER = "0b".repeat(32), PLACE = "https://works.test";
const h = (b) => hex(b);
const sha = (b) => createHash("sha256").update(b).digest("hex");
const file = (name, text = name) => Object.assign(new Blob([text]), { name });
const fail = (code, about = "") => Object.assign(new Error(code), { code, about });
const read = (p) => readFileSync(new URL(p, import.meta.url), "utf8");

const workBytes = (seller, stolen = false) => concat(fromHex(seller), new Uint8Array(40), Uint8Array.of(stolen ? 1 : 0));
const number8 = (n) => { const b = new Uint8Array(8); new DataView(b.buffer).setBigUint64(0, BigInt(n), true); return b; };

/** What stays when the app is closed: ledger, hosts, store. */
function world() {
  const w = {
    ledger: new Map(), cases: new Map(), shelf: new Map(), hosts: new Set(), entries: new Map(), files: new Map(), keys: new Set(),
    acts: [], published: [], checks: [], next: 1, works: PLACE, full: false, limit: RULES.openOffers, made: [],
    /** By title or text of a file: what goes wrong with it. */
    refuses: new Set(), answer: () => null, onAct: () => {}, onPublish: () => {}, host: () => null,
  };
  const waiting = () => w.cases.size;
  w.offer = (item) => {
    if (w.refuses.has(item) || waiting() >= w.limit) return;
    if (w.ledger.has(h(M.at.work(fromHex(item))))) return;
    w.cases.set(item, w.next);
    w.ledger.set(h(M.at.caseOf(fromHex(ME), fromHex(item))), number8(w.next++));
  };
  w.close = (item, seller = ME, stolen = false) => {
    w.cases.delete(item);
    w.ledger.delete(h(M.at.caseOf(fromHex(ME), fromHex(item))));
    if (seller) w.ledger.set(h(M.at.work(fromHex(item))), workBytes(seller, stolen));
  };
  return w;
}

/** The app opened in a world. */
function app(w, { rules = {}, make } = {}) {
  for (const [k, v] of [["isSecureContext", true], ["indexedDB", {}], ["navigator", { locks: {} }]]) {
    Object.defineProperty(globalThis, k, { configurable: true, value: v });
  }
  const box = new Map();
  const D = {
    current: () => ({ account: ME, audience: "0x" + "ee".repeat(32) }),
    keyRaw: () => Uint8Array.of(0, 1),
    serviceInfo: async () => ({ works: w.works, chat: { mailbox: { key: "aa".repeat(32), relays: [] } } }),
    read: async (at) => w.ledger.get(h(at)) ?? null,
    under: async (at) => [...w.ledger.keys()].filter((k) => k.startsWith(h(at))).map(fromHex),
    prove: async () => ({ kind: "ed25519", signature: new Uint8Array(64) }),
    act: async (call) => {
      await w.onAct();
      assert.deepEqual([...call.slice(0, 2)], [31, 9]);
      const items = [];
      for (let i = 3; i < call.length; i += 32) items.push(h(call.slice(i, i + 32)));
      assert.equal(call[2] >> 2, items.length);
      w.acts.push(items.length);
      items.forEach(w.offer);
    },
  };
  let draft = null;
  const module = {
    lookOver: (text) => {
      const o = JSON.parse(text);
      if (!o.declared) throw fail("not-declared");
      if (/gutschein/i.test(o.title)) throw fail("banned", "money/gutschein");
      if (/gutschein/i.test(o.text)) return JSON.stringify({ reason: "money", words: "gutschein" });
      if (o.category === 26) throw fail("field", "category");
      return undefined;
    },
    own: () => JSON.stringify([...w.shelf.values()].map((offer) => ({ hash: "ff", offer, removed: null }))),
    lock: (item, work, sample) => {
      assert.equal(sha(work), item);
      w.keys.add(item);
      return JSON.stringify({ work: { id: sha("locked" + item), bytes: work.length + 16 }, sample: sample ? { id: sha("s" + h(sample)), bytes: sample.length } : null });
    },
    hasKey: (item) => w.keys.has(item),
    draft: (me, key, change) => { draft = JSON.parse(change); return new Uint8Array(32); },
    publish: () => {
      w.onPublish(draft);
      for (const o of draft.put) {
        assert.ok(w.ledger.has(h(M.at.work(fromHex(o.id)))), "only what is registered goes on the shelf");
        w.shelf.set(o.id, { since: 1, country: null, ...o });
      }
      w.published.push(draft.put.length);
      return JSON.stringify([{ host: "a", changed: null }]);
    },
    give: (item, work) => {
      assert.ok(w.keys.has(item) && sha(work) === item);
      const no = w.host(item);
      if (!no) { assert.ok(w.shelf.has(item), "a host wants what an offer names"); w.hosts.add(item); }
      return JSON.stringify([{ host: "a", code: "net" }, no ? { host: "b", code: no } : { host: "b", changed: null }]);
    },
    close: () => undefined, ordered: () => JSON.stringify(w.order), sendKey: () => { w.sentKey = true; return JSON.stringify([{ host: "a", changed: null }]); },
  };
  // Made ready: the words of the file in capitals; the first four are free.
  const fake = {
    stop: () => {},
    ready: make ?? (async (f, name, { rules: how }) => {
      const text = await f.text();
      w.made.push(name);
      assert.equal(how.file_bytes, MAX_WORK);
      if (/broken/.test(text)) throw fail("damaged", "not a sound at all");
      const data = new TextEncoder().encode(text.toUpperCase()), taste = data.slice(0, 4);
      const one = (role, d) => ({ role, ending: "mp3", mime: "audio/mpeg", bytes: d.length, sha256: sha(d), data: d });
      return { kind: "sound", facts: [], notes: [], files: [one("work", data), one({ size: 1080 }, data), one("taste", taste)] };
    }),
  };
  const send = async (url, { body, headers }) => {
    assert.equal(headers, undefined, "a plain request: the browser asks nothing before it");
    assert.equal(body.type, "");
    const n = Number(url.slice(`${PLACE}/v1/check/`.length));
    const item = [...w.cases].find(([, c]) => c === n)?.[0];
    w.checks.push(item);
    const own = await w.answer(item, n);
    const [status, said] = own ?? [200, { found: "new", brought: true, transaction: "0x" }];
    if (status === 200 && said.found === "new" && said.brought) {
      assert.equal(sha(new Uint8Array(await body.arrayBuffer())), item);
      w.close(item);
    }
    return { status, json: async () => said };
  };
  const db = async () => ({
    close() {},
    entries: async () => [["s-1", Uint8Array.of(1)], ...w.entries],
    step: async ({ put, drop }) => { if (w.stuck) throw new Error("full"); drop.forEach((n) => w.entries.delete(n)); put.forEach(([n, v]) => w.entries.set(n, v)); },
    file: async (n) => w.files.get(n), files: async () => [...w.files.keys()],
    keepFiles: async ({ put = [], drop = [] }) => {
      if (put.length && w.full) throw new Error("QuotaExceededError");
      drop.forEach((n) => w.files.delete(n)); put.forEach(([n, v]) => w.files.set(n, v));
    },
  });
  let opened = null;
  const MarketPhone = { open: async (...args) => {
    opened = args;
    return new Proxy({}, { get: (_, name) => (name === "then" ? undefined : async (...a) => { if (!module[name]) throw fail("app", String(name)); return module[name](...a); }) });
  } };
  const engine = market({
    D, store: { get: (k) => box.get(k) ?? null, set: (k, v) => box.set(k, v) }, rules: { ...RULES, open: true, ...rules },
    module: async () => ({ MarketPhone, marketLabels: () => '[{"code":1,"name":"snippet"}]' }), db, lock: async () => () => {}, goods: fake, send, room: async () => true,
    wait: async (check) => { for (let i = 0; i < 3; i++) { const v = await check().catch(() => null); if (v) return v; } return null; },
  });
  return { engine, up: engine.upload, opened: () => opened };
}
const all = { price: 100, declared: true, category: 1, label: 2, lang: "de" };
const many = (n, from = 1) => Array.from({ length: n }, (_, i) => file(`song_${from + i}.wav`, `la la ${from + i}`));
const states = (list) => list.map((r) => r.state);

test("prices, titles and the place of the check", () => {
  assert.deepEqual([0, 1, 99].map((n) => priceAt({ from: 1, by: 1 }, n)), [1, 2, 100]);
  assert.equal(priceAt(250, 7), 250);
  for (const bad of [0, -1, 1.5, "7", NaN, Infinity, null, undefined, {}, { from: 1 }, { from: 3, by: -1.5 }, 1e11 + 1]) assert.equal(priceAt(bad, 1), null, String(bad));
  assert.equal(priceAt({ from: 3, by: -1 }, 3), null, "a step down ends above zero");
  assert.equal(titleOf("Mein_schönes  Lied.final.wav", 80), "Mein schönes Lied.final");
  assert.equal([...titleOf("🎵".repeat(100) + ".mp3", 80)].length, 80);
  assert.equal(worksAt("https://works.example.org/"), "https://works.example.org");
  assert.equal(worksAt("http://localhost:8790"), "http://localhost:8790");
  for (const bad of ["http://works.example.org", "javascript:alert(1)", "file:///etc", "", null, undefined, {}]) assert.equal(worksAt(bad), null);
});

test("the values are those of rules/alpha.toml", () => {
  const toml = read("../../rules/alpha.toml");
  const value = (name) => toml.match(new RegExp(`\\n\\[${name.replaceAll(".", "\\.")}\\]\\nvalue = ([^\\n]+)\\n`))?.[1];
  const f = RULES.formats;
  assert.equal(RULES.openOffers, Number(value("goods.open_offers")));
  assert.deepEqual(f.kinds, JSON.parse(value("formats.kinds")));
  assert.deepEqual([f.kbps, f.speech_kbps, f.preview, f.overlap], ["sound.kbps", "sound.speech_kbps", "pictures.preview", "things.overlap"].map((n) => Number(value(`formats.${n}`))));
  assert.equal(`"${f.taste} seconds"`, value("formats.sound.taste"));
  assert.deepEqual(f.sizes, JSON.parse(value("formats.pictures.sizes")));
  // Works the check takes, locked, are within what an offer may name.
  assert.match(read("../../services/works/src/http.rs"), /MAX_FILE: usize = 100 \* 1024 \* 1024;/);
  assert.ok(MAX_WORK * 1.001 < RULES.fileBytes);
  assert.match(read("../../pallets/works/src/lib.rs"), new RegExp(`MOST_AT_ONCE: u32 = ${M.MOST_AT_ONCE};`));
});

test("a hundred files: five rounds, two confirmations each, a price step", async () => {
  const w = world(), { up, engine, opened } = app(w);
  const added = await up.add(many(100), { ...all, price: { from: 1, by: 1 } });
  assert.deepEqual([added[0].title, added[0].price, added[99].price], ["song 1", 1, 100]);
  const list = await up.run();
  assert.ok(list.every((r) => r.state === "done"), JSON.stringify(states(list)));
  assert.deepEqual([w.acts, w.published], [[20, 20, 20, 20, 20], [20, 20, 20, 20, 20]]);
  assert.deepEqual([w.hosts.size, w.shelf.size, w.checks.length], [100, 100, 100]);
  const o = w.shelf.get(sha("LA LA 7"));
  assert.deepEqual([o.price, o.label, o.category, o.title, o.lang, o.sample.bytes, o.photos], [7, 2, 1, "song 7", "de", 4, []]);
  assert.equal(w.files.size, 0, "nothing is left lying about");
  assert.deepEqual(list[0].others, [{ role: { size: 1080 }, ending: "mp3", bytes: 7 }]);
  // The market's module never sees the queue's entries.
  assert.deepEqual(opened()[3].map(([n]) => n), ["s-1"]);
  const sale = await engine.onSale();
  assert.deepEqual([sale.length, sale[0].key, sale[0].queue], [100, true, "done"]);
  // Nothing more to do: nothing is asked for.
  await up.run();
  assert.equal(w.acts.length, 5);
  // `changes_per_day`: a full shelf fits into one day.
  assert.ok(Math.ceil(RULES.most / RULES.openOffers) <= RULES.changesPerDay);
});

test("bad files stop none of the others, and each says why", async () => {
  const w = world(), { up } = app(w);
  const taken = sha("SOMEBODY'S"), dull = sha("DULL"), bad = sha("BAD WORDS"), odd = sha("ODD");
  w.ledger.set(h(M.at.work(fromHex(taken))), workBytes(OTHER));
  w.refuses.add(odd);
  w.answer = (item) => ({ [dull]: [422, { error: "unreadable", message: "no words in it" }], [bad]: [451, { message: "x".repeat(9999) }] })[item] ?? null;
  await up.add([
    file("good1.wav", "good 1"), file("broken.wav", "broken"), file("empty.wav", ""), file("same.wav", "good 1"),
    { file: file("card.wav"), title: "Gutschein 10 Euro" }, { file: file("maybe.wav"), text: "kein Gutschein" }, { file: file("sure.wav"), text: "kein Gutschein", sure: true },
    file("theirs.wav", "somebody's"), file("dull.wav", "dull"), file("bad.wav", "bad words"), file("odd.wav", "odd"),
    { file: file("free.wav"), price: 0 }, { file: file("bike.wav"), category: 26 }, { file: file("mine.wav"), declared: false }, "no file", { file: file("tiny.wav", "tin") },
    { file: file("s.wav"), sample: file("x.wav", "s.wav") }, { file: file("t.wav"), sample: file("y.wav", "broken") }, file("good2.wav", "good 2"),
  ], all);
  // The one the ledger alone refuses is tried once more in the next run.
  await up.run();
  const list = Object.fromEntries((await up.run()).map((r) => [r.name, [r.state, r.why, r.about]]));
  assert.deepEqual(list["good1.wav"], ["done", null, ""]);
  assert.deepEqual(list["good2.wav"], ["done", null, ""]);
  assert.deepEqual(list["sure.wav"], ["done", null, ""]);
  assert.deepEqual(list["broken.wav"], ["refused", "damaged", "not a sound at all"]);
  assert.deepEqual(list["empty.wav"].slice(0, 2), ["refused", "empty"]);
  assert.deepEqual(list["same.wav"], ["refused", "twice", "good1.wav"]);
  assert.deepEqual(list["card.wav"], ["refused", "banned", "money/gutschein"]);
  assert.deepEqual(list["maybe.wav"], ["refused", "doubt", "money/gutschein"]);
  assert.deepEqual(list["theirs.wav"].slice(0, 2), ["refused", "taken"]);
  assert.deepEqual(list["dull.wav"], ["refused", "unreadable", "no words in it"]);
  assert.deepEqual([list["bad.wav"][1], list["bad.wav"][2].length], ["forbidden", 300]);
  assert.deepEqual(list["odd.wav"].slice(0, 2), ["refused", "ledger"]);
  assert.deepEqual(list["free.wav"], ["refused", "field", "price"]);
  assert.deepEqual(list["bike.wav"], ["refused", "field", "category"]);
  assert.deepEqual(list["mine.wav"].slice(0, 2), ["refused", "not-declared"]);
  assert.deepEqual(list[""].slice(0, 2), ["refused", "empty"]);
  assert.deepEqual([list["tiny.wav"][0], w.shelf.get(sha("TIN")).sample], ["done", null], "the whole work is no sample");
  assert.deepEqual(list["s.wav"], ["refused", "sample", "the work itself"]);
  assert.deepEqual(list["t.wav"], ["refused", "sample", "damaged"]);
  assert.ok(!w.checks.includes(taken) && !w.cases.has(taken), "never handed in: it would count against the seller");
  assert.equal(w.shelf.size, 4);
  // Corrected: the file is still here, nobody picks it again.
  const n = (await up.list()).find((r) => r.name === "card.wav").n;
  assert.equal((await up.change(n, { title: "Zehn Lieder" })).state, "waiting");
  assert.equal((await up.run()).find((r) => r.n === n).state, "done");
  // Another file in place of a damaged one.
  const b = (await up.list()).find((r) => r.name === "broken.wav").n;
  assert.equal((await up.change(b, { file: file("whole.wav") })).name, "whole.wav");
  assert.equal((await up.run()).find((r) => r.n === b).state, "done");
  await assert.rejects(up.change(b, { title: "x" }), { code: "on-sale" });
  await up.remove(n, b);
  assert.ok(!(await up.list()).some((r) => r.n === n));
  await assert.rejects(up.remove(n), { code: "gone" });
});

test("it goes on after a break at any step, and does nothing twice", async () => {
  // The app ends in the middle of the n-th thing it asks of the world.
  for (let stop = 1; stop < 200; stop++) {
    const w = world();
    let left = stop, broken = false, dead = false;
    // From then on nothing of this app reaches the world any more.
    const crash = () => { if (!broken && --left === 0) broken = dead = true; if (dead) throw new Error("the battery is empty"); };
    let first = app(w);
    await first.up.add(many(3), all);
    const die = (name) => { const f = w[name]; w[name] = (...a) => { crash(); return f(...a); }; };
    ["onAct", "onPublish", "answer", "host"].forEach(die);
    const [set, del] = [w.entries.set.bind(w.entries), w.files.delete.bind(w.files)];
    w.entries.set = (...a) => { crash(); return set(...a); };
    w.files.delete = (...a) => { crash(); return del(...a); };
    const keep = w.files.set.bind(w.files);
    w.files.set = (...a) => { crash(); return keep(...a); };
    await first.up.run().catch(() => {});
    dead = false;
    const second = app(w);
    const list = await second.up.run();
    assert.deepEqual(states(list), ["done", "done", "done"], `stopped at ${stop}: ${JSON.stringify(list.map((r) => [r.state, r.why]))}`);
    assert.deepEqual([w.shelf.size, w.hosts.size, w.files.size], [3, 3, 0]);
    assert.ok(w.acts.reduce((a, b) => a + b, 0) <= 6 && w.next === 4, "each work has one case");
    if (!broken) return;
  }
  assert.fail("it never got through");
});

test("the answer of the hosts got lost: not published a second time", async () => {
  const w = world(), first = app(w);
  await first.up.add(many(2), all);
  let once = true;
  const step = w.entries.set.bind(w.entries);
  w.onPublish = () => { w.entries.set = () => { if (once) throw new Error("off"); }; };
  await first.up.run().catch(() => {});
  once = false;
  w.entries.set = step;
  w.onPublish = () => {};
  assert.equal(w.published.length, 1);
  assert.deepEqual(states(await app(w).up.run()), ["done", "done"]);
  assert.equal(w.published.length, 1);
});

test("a phone without room asks for the files again, and takes no other", async () => {
  const w = world();
  w.full = true;
  const a = app(w);
  await a.up.add(many(2), all);
  w.works = null; // no place to check yet
  let list = await a.up.run();
  assert.deepEqual(list.map((r) => [r.state, r.why]), [["checking", "no-check"], ["checking", "no-check"]]);
  // After the break nothing of the files is left.
  w.works = PLACE;
  const b = app(w);
  assert.deepEqual((await b.up.list()).map((r) => r.needsFile), [true, true]);
  list = await b.up.run();
  assert.deepEqual(list.map((r) => [r.state, r.why, r.needsFile]), [["checking", "file", true], ["checking", "file", true]]);
  assert.equal(await b.up.again([file("other.wav"), file("song_1.wav", "la la 1"), file("song_2.wav", "la la X")]), 2);
  list = await b.up.run();
  assert.deepEqual(list.map((r) => [r.state, r.why, r.needsFile]), [["done", null, false], ["checking", "other-file", true]]);
  assert.equal(await b.up.again([file("song_2.wav", "la la 2")]), 1);
  assert.deepEqual(states(await b.up.run()), ["done", "done"]);
  // Works that only lack their file leave the way free for new ones.
  const c = world();
  c.full = true;
  c.works = null;
  const d = app(c);
  await d.up.add(many(20), all);
  await d.up.run();
  c.works = PLACE; c.limit = 100;
  const e = app(c, { rules: { openOffers: 25 } });
  await e.up.add([file("new.wav")], all);
  assert.equal((await e.up.run()).at(-1).state, "done");
});

test("a work like another one is held, and never handed in again by itself", async () => {
  const w = world(), a = app(w), item = sha("LIKE");
  w.answer = (i) => (i === item ? [200, { found: "alike", brought: true, earlier: OTHER, alikePercent: 81 }] : null);
  await a.up.add([file("like.wav", "like"), file("fine.wav")], all);
  let list = await a.up.run();
  assert.deepEqual([list[0].state, list[0].why, list[0].found], ["checking", "alike", { earlier: OTHER, percent: 81 }]);
  assert.equal(list[1].state, "done");
  await a.up.run();
  assert.equal(w.checks.filter((i) => i === item).length, 1, "the file travels once");
  // Decided against the seller: the case is gone and the work is not in the registry.
  w.close(item, null);
  list = await app(w).up.run();
  assert.deepEqual([list[0].state, list[0].why], ["refused", "lapsed"]);
  assert.equal(w.acts.length, 1);
  // What a service says beside the point is not shown.
  const x = world(), b = app(x);
  x.answer = () => [200, { found: "alike", brought: true, earlier: "<img src=x>", alikePercent: "many" }];
  await b.up.add([file("a.wav")], all);
  assert.deepEqual((await b.up.run())[0].found, { earlier: null, percent: null });
});

test("a work taken from the registry between check and shelf is not offered", async () => {
  const w = world(), a = app(w), item = sha("LA LA 1");
  await a.up.add(many(2), all);
  w.onPublish = () => { throw fail("net"); };
  await assert.rejects(a.up.run(), { code: "net" });
  assert.deepEqual(states(await a.up.list()), ["locked", "locked"]);
  w.close(item, ME, true);
  w.onPublish = () => {};
  const list = await a.up.run();
  assert.deepEqual(list.map((r) => [r.state, r.why]), [["refused", "taken"], ["done", null]]);
});

test("the ledger refuses the seller, the seller refuses, the market is closed: nothing is lost", async () => {
  const w = world(), a = app(w);
  await a.up.add(many(3), all);
  w.limit = 0;
  await assert.rejects(a.up.run(), { code: "refused" });
  w.limit = 20;
  w.onAct = () => { throw fail("aborted"); };
  await assert.rejects(a.up.run(), { code: "aborted" });
  assert.deepEqual(states(await a.up.list()), ["ready", "ready", "ready"]);
  w.onAct = () => {};
  assert.deepEqual(states(await a.up.run()), ["done", "done", "done"]);
  const shut = app(world(), { rules: { open: false } });
  await shut.up.add(many(1), all);
  await assert.rejects(shut.up.run(), { code: "closed" });
  // The store takes nothing: the run stops before the ledger is asked.
  const x = world(), b = app(x);
  await b.up.add(many(1), all);
  x.stuck = true;
  await assert.rejects(b.up.run(), { code: "not-kept" });
  assert.equal(x.acts.length, 0);
});

test("works that wait already leave fewer places", async () => {
  const w = world(), a = app(w);
  for (let i = 0; i < 18; i++) w.offer(sha(`elsewhere ${i}`));
  await a.up.add(many(5), all);
  assert.deepEqual(states(await a.up.run()), new Array(5).fill("done"));
  assert.deepEqual(w.acts, [2, 2, 1]);
  for (let i = 18; i < 20; i++) w.offer(sha(`elsewhere ${i}`));
  await a.up.add([file("last.wav")], all);
  assert.deepEqual((await a.up.run()).at(-1).why, "no-place");
  assert.equal(w.acts.length, 3, "no confirmation for nothing");
});

test("the check or the hosts are away: later, and not once per file", async () => {
  const w = world(), a = app(w);
  let asked = 0;
  w.answer = () => { asked++; throw new TypeError("Failed to fetch"); };
  await a.up.add(many(5), all);
  let list = await a.up.run();
  assert.equal(asked, 1);
  assert.ok(list.every((r) => r.state === "checking" && r.why === "no-check"));
  // Busy, or not told the ledger yet, or a node behind: tried again later.
  let turn = 0;
  w.answer = () => [[503, { message: "too busy" }], [200, { found: "new", brought: false }], [404, { error: "no-case" }]][turn++ % 3] ?? null;
  list = await a.up.run();
  assert.ok(list.every((r) => r.state === "checking" && r.why === "later"), JSON.stringify(list.map((r) => r.why)));
  w.answer = () => null;
  w.host = () => "full";
  list = await a.up.run();
  assert.ok(list.every((r) => r.state === "on-shelf" && r.why === "net"));
  w.host = () => null;
  assert.deepEqual(states(await a.up.run()), new Array(5).fill("done"));
  assert.equal(w.published.length, 1);
});

test("stopped, it stays where it is; closed, it is read anew", async () => {
  const w = world(), a = app(w);
  w.answer = () => { a.up.stop(); return null; };
  await a.up.add(many(3), all);
  const list = await a.up.run();
  assert.ok(!list.every((r) => r.state === "done"));
  assert.equal(a.up.isRunning(), false);
  w.answer = () => null;
  assert.equal(a.up.run(), a.up.run(), "one run at a time");
  await assert.rejects(a.up.remove(1), { code: "busy" });
  await a.engine.close();
  assert.deepEqual(states(await a.up.run()), ["done", "done", "done"]);
  let seen = 0;
  a.up.watch(() => { seen++; });
  await a.up.add(many(1, 9), all);
  assert.ok(seen > 0);
});

test("too many for one shelf, too much for one seller", async () => {
  const w = world(), a = app(w, { rules: { most: 3, sellerFileBytes: 60 } });
  const added = await a.up.add(many(4), all);
  assert.deepEqual(added.map((r) => r.why), [null, null, null, "too-many"]);
  const list = await a.up.run();
  assert.deepEqual(list.map((r) => [r.state, r.why]), [["done", null], ["done", null], ["refused", "too-much"], ["refused", "too-many"]]);
  assert.equal(w.shelf.size, 2);
});

test("the same work once more renews its offer and keeps its photos", async () => {
  const w = world(), a = app(w);
  await a.up.add(many(1), all);
  await a.up.run();
  const item = sha("LA LA 1"), photo = { sha256: "ab".repeat(32), bytes: 9 };
  w.shelf.get(item).photos = [photo];
  w.hosts.clear();
  await a.up.add(many(1), { ...all, price: 200, title: "Neu" });
  assert.equal((await a.up.run()).at(-1).state, "done");
  assert.deepEqual([w.acts.length, w.shelf.size, w.hosts.size], [1, 1, 1]);
  const o = w.shelf.get(item);
  assert.deepEqual([o.price, o.title, o.photos], [200, "Neu", [photo]]);
});

test("who paid gets the key from the phone that has it", async () => {
  const w = world(), { engine } = app(w), item = sha("LA LA 1");
  w.order = { sale: { number: 7, delivery: "digital" }, fits: true, offer: { id: item, work: { id: "00", bytes: 1 } } };
  await assert.rejects(engine.sent("0c".repeat(32)), { code: "no-key" });
  assert.equal(w.sentKey, undefined);
  w.keys.add(item);
  await engine.sent("0c".repeat(32)).catch(() => {}); // the ledger of this world knows no sales
  assert.equal(w.sentKey, true);
  w.sentKey = undefined;
  w.order.fits = "price";
  await assert.rejects(engine.sent("0c".repeat(32)), { code: "other-purchase" });
  assert.equal(w.sentKey, undefined);
  assert.deepEqual(await engine.labels(), [{ code: 1, name: "snippet" }]);
});

test("a worker per file: it ends with the file, on time, and without the app", async () => {
  const ended = [];
  const worker = (answer) => () => {
    const w = { postMessage: () => queueMicrotask(() => answer(w)), terminate: () => ended.push(1) };
    return w;
  };
  const how = { rules: {} }, one = (answer, more = {}) => goods({ worker: worker(answer), ...more }).ready(file("a.mp3"), "a.mp3", how);
  await assert.rejects(one((w) => w.onmessage({ data: { missing: "404" } })), { code: "no-module" });
  await assert.rejects(one((w) => w.onerror({ preventDefault() {} })), { code: "no-module" });
  await assert.rejects(one((w) => { w.onmessage({ data: { begun: true } }); w.onerror({}); }), { code: "stopped" });
  await assert.rejects(one((w) => w.onmessage({ data: { stopped: "unreachable" } })), { code: "stopped", about: "unreachable" });
  await assert.rejects(one((w) => w.onmessage({ data: { head: { refused: { code: "damaged", words: "x" } }, files: [] } })), { code: "damaged", about: "x" });
  await assert.rejects(one(() => {}, { seconds: 0.01 }), { code: "too-slow" });
  await assert.rejects(goods({ worker: () => { throw new Error("no workers"); } }).ready(file("a"), "a", how), { code: "no-module" });
  const g = goods({ worker: worker(() => g.stop()) });
  await assert.rejects(g.ready(file("a"), "a", how), { code: "aborted" });
  assert.equal(ended.length, 7);
});

const built = new URL("../features/market/goods-module_bg.wasm", import.meta.url);
test("the real module makes files ready through its plain doors", { skip: !existsSync(built) && "goods module not built here" }, async () => {
  const { initSync } = await import("../features/market/goods-module.js");
  const w = initSync({ module: readFileSync(built) });
  const rules = { ...RULES.formats, file_bytes: MAX_WORK, sample_bytes: RULES.sampleBytes };
  const enc = new TextEncoder();
  const ask = (name, bytes) => run(w, { op: "ready", name, rules }, [bytes]);
  const { head: { good }, files } = ask("story.txt", enc.encode("Once upon a time."));
  assert.deepEqual([good.kind, good.files[0].ending, sha(files[0])], ["practical", "txt", good.files[0].sha256]);
  assert.equal(ask("story.txt", enc.encode("MZ\u0000\u0001program")).head.refused.code.length > 0, true);
  // A second of sound becomes an MP3.
  const wav = new Uint8Array(44 + 88200), v = new DataView(wav.buffer);
  wav.set(enc.encode("RIFF")); v.setUint32(4, 36 + 88200, true); wav.set(enc.encode("WAVEfmt "), 8);
  v.setUint32(16, 16, true); v.setUint16(20, 1, true); v.setUint16(22, 1, true); v.setUint32(24, 44100, true); v.setUint32(28, 88200, true); v.setUint16(32, 2, true); v.setUint16(34, 16, true);
  wav.set(enc.encode("data"), 36); v.setUint32(40, 88200, true);
  for (let i = 0; i < 44100; i++) v.setInt16(44 + 2 * i, i % 100 < 50 ? 4000 : -4000, true);
  const sound = ask("Lied.wav", wav);
  assert.deepEqual([sound.head.good.kind, sound.head.good.files[0].ending, sound.head.good.files[0].bytes], ["sound", "mp3", sound.files[0].length]);
  assert.equal(sha(sound.files[0]), sound.head.good.files[0].sha256);
});
