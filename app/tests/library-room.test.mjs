// SPDX-License-Identifier: AGPL-3.0-only
// The library, the viewer and the player (own.js, player.js) on a pretended
// page: what happens when a file comes late and somebody has gone on
// meanwhile. What a real browser shows: tests/access/library.mjs.
import { test } from "node:test";
import assert from "node:assert/strict";
import { Part, wait } from "./pretend-page.mjs";

const listeners = {};
class Sound extends Part {
  paused = true; currentTime = 0; duration = 100; src = "";
  async play() { if (!this.src) throw new Error("no source"); this.paused = false; await this.does("play"); }
  load() {}
  pause() { if (this.paused) return; this.paused = true; this.does("pause"); }
  removeAttribute(k) { if (k === "src") { this.src = ""; this.currentTime = 0; } }
}
const work = (n, more = {}) => ({ order: `o${n}`, item: `i${n}`, title: `Work ${n}`, nr: 1, from: null, category: 1, lang: "en", here: true, ending: "mp3", key: true, bytes: 9, ...more });

/** `works` of the library; `open(order)`: how long it takes and what comes. */
async function room({ works, tickets = [], open = () => ({}), listening }) {
  const parts = new Map(), $ = (sel) => { if (!parts.has(sel)) parts.set(sel, Object.assign(new Part(), { classList: { set: new Set(), toggle(c, y) { if (y) this.set.add(c); else this.set.delete(c); }, contains(c) { return this.set.has(c); } } })); return parts.get(sel); };
  let sound; const urls = new Set(); let made = 0;
  Object.assign(globalThis, {
    document: { querySelector: $, createElement: (tag) => new Part(tag), createElementNS: () => new Part(), hidden: false, addEventListener() {} },
    IntersectionObserver: class { observe() {} unobserve() {} }, Option: class { constructor(text, value) { Object.assign(this, { text, value: String(value) }); } },
    Audio: class extends Sound { constructor() { super(); sound = this; } }, location: { hash: "" },
    addEventListener: (n, f) => { (listeners[n] = listeners[n] ?? []).push(f); }, setInterval: () => 0,
  });
  listeners.hashchange = [];
  URL.createObjectURL = () => { const u = `blob:${++made}`; urls.add(u); return u; };
  URL.revokeObjectURL = (u) => urls.delete(u);
  const [{ look }, { owning }, { RULES }] = await Promise.all(["look", "own", "rules"].map((n) => import(`../features/market/${n}.js`)));
  const kept = new Map(), places = new Map(), bought = [];
  let screen = "", screens = {};
  const go = (n) => { screen = n; globalThis.location.hash = `#${n}`; listeners.hashchange.forEach((f) => f()); screens[n]?.(); };
  const core = {
    store: { get: (k) => kept.get(k) ?? null, set: (k, v) => kept.set(k, v) }, go, toast() {}, shows: (n) => (n === screen ? "on" : ""),
    words: { t: (s, v = {}) => s.replace(/\{(\w+)\}/g, (_, k) => v[k]), lang: "en", locale: "en", decimal: "." },
    ui: { plain: (e) => e.code ?? String(e), lock() {}, row: (run, ...inside) => { const li = new Part(), b = new Part(); b.addEventListener("click", run); b.append(...inside); li.append(b); li.firstElementChild = b; b.removeAttribute = () => {}; return li; } },
  };
  const KIND = { mp3: "sound", svg: "picture", docx: "other" };
  const engine = async () => ({
    isOpen: () => true, library: async () => ({ works, tickets, elsewhere: 0 }), lacksKeys: () => [], fetchKeys: async () => {},
    async openWork(order) { const w = works.find((x) => x.order === order), { ms = 0, fail } = open(order); await wait(ms); if (fail) throw Object.assign(new Error(fail), { code: fail }); return { blob: new Blob(["x"]), kind: KIND[w.ending ?? w.is], ending: w.ending ?? w.is, chapters: [], subtitles: [], hosts: [], stays: true }; },
    placeIn: (o) => places.get(o) ?? 0, setPlace: (o, i, at) => places.set(o, at),
    listening: async () => listening, song: async () => { await wait(2); return { blob: new Blob(["x"]), kind: "sound", ending: "mp3", chapters: [], stays: false }; },
    keepCost: async () => 40, keep: async (order, song, { cost }) => { bought.push([order, song.offer.id, cost]); return { order: "new" }; },
  });
  const own = owning({ core, engine, look: look({ ...core, engine }), rules: RULES, active() {}, openSale() {}, hidden: async () => null, reportMenu() {} });
  screens = own.render;
  const press = async (sel, n = null) => { await (n === null ? $(sel) : $(sel).children[n].children[0]).does("click"); await wait(5); };
  return { $, go, press, own, places, urls, bought, sound: () => sound, screen: () => screen, async list() { go("library"); await wait(5); } };
}

test("a file that comes late paints nothing over the work somebody has opened since", async () => {
  const r = await room({ works: [work(1, { here: false, ending: null, is: "docx" }), work(2, { ending: "svg" })], open: (o) => ({ ms: o === "o1" ? 40 : 1 }) });
  await r.list();
  await r.press("#library-works", 0);
  assert.equal(r.screen(), "viewer");
  await r.list();
  await r.press("#library-works", 1);
  const words = r.$("#viewer-note").textContent;
  await wait(60);
  assert.deepEqual([r.$("#viewer-title").textContent, r.$("#viewer-note").textContent, r.$("#viewer-shown").children.length], ["Work 2", words, 1]);
});

test("who has left hears nothing: not when the file comes late, and not when it played", async () => {
  const r = await room({ works: [work(1), work(2, { here: false, ending: null, is: "mp3" })], open: () => ({ ms: 20 }) });
  await r.list();
  await r.press("#library-works", 0);
  await r.list();
  await wait(40);
  assert.equal(r.sound().paused, true);
  // Fetched in the viewer, left before it was there: it does not call back into the player.
  await r.press("#library-works", 1);
  await r.list();
  await wait(40);
  assert.deepEqual([r.screen(), r.sound().paused], ["library", true]);
  await r.press("#library-works", 0);
  await wait(40);
  assert.equal(r.sound().paused, false);
  r.sound().currentTime = 42;
  await r.list();
  assert.deepEqual([r.sound().paused, r.places.get("o1"), r.urls.size], [true, 42, 0]);
});

test("a sound that was fetched goes from the viewer to the player and begins where one stopped", async () => {
  const r = await room({ works: [work(1, { here: false, ending: null, is: "mp3" })] });
  r.places.set("o1", 33);
  await r.list();
  await r.press("#library-works", 0);
  await wait(20);
  assert.deepEqual([r.screen(), r.sound().currentTime, r.sound().paused], ["player", 33, false]);
  r.sound().currentTime = 99;
  await r.sound().does("ended");
  assert.equal(r.places.get("o1"), 0);
});

test("what fails says why, offers to try again, and does", async () => {
  let no = "net";
  const r = await room({ works: [work(1, { here: false, ending: null, is: "docx" })], open: () => ({ fail: no }) });
  await r.list();
  await r.press("#library-works", 0);
  assert.deepEqual([r.$("#viewer-note").textContent.includes("cannot be reached"), r.$("#viewer-again").hidden, r.$("#viewer-do").hidden], [true, false, true]);
  no = null;
  await r.press("#viewer-again");
  assert.deepEqual([r.$("#viewer-again").hidden, r.$("#viewer-do").hidden], [true, false]);
});

test("a song of a ticket is kept only after its price was shown, and not by a double tap", async () => {
  const song = (n) => ({ seller: "s", hash: `h${n}`, pieces: 1, offer: { id: `i${n}`, title: `Song ${n}`, lang: "en", category: 1, price: 50 } });
  const r = await room({ works: [], tickets: [{ order: "t", seller: "s", offer: { id: "x", title: "An hour", lang: "en", category: 1, ticket: 60 } }], listening: { left: 3600, begun: false, songs: [song(1), song(2)] } });
  await r.list();
  await r.press("#library-tickets", 0);
  await r.press("#ticket-songs", 0);
  await r.press("#ticket-songs", 0);
  assert.equal(r.screen(), "ticket", "the time does not begin by a double tap");
  await wait(750);
  await r.press("#ticket-songs", 1);
  assert.equal(r.screen(), "player");
  await r.press("#player-keep");
  await r.press("#player-keep");
  assert.deepEqual(r.bought, []);
  await wait(750);
  await r.press("#player-keep");
  assert.deepEqual(r.bought, [["t", "i2", 40]]);
});
