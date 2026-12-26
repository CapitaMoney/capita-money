// SPDX-License-Identifier: AGPL-3.0-only
// The selling form and the camera screen of the market (sell.js, quick.js) on
// a pretended page, for tests of what happens when answers come late or
// somebody goes back and forth: everything that waits can be made to wait as
// long as the test likes. What a real browser shows: tests/access/quick.mjs.
export class Part {
  constructor(tag = "div") { Object.assign(this, { tag, children: [], on: {}, text: "", dataset: {}, said: {}, hidden: false, disabled: false }); }
  get textContent() { return this.text; }
  set textContent(v) { this.text = String(v ?? ""); }
  get value() { return this.picks ? this.picked?.value ?? "" : this.typed ?? ""; }
  set value(v) { if (this.picks) this.picked = this.children.find((o) => String(o.value) === String(v)); else this.typed = String(v ?? ""); }
  replaceChildren(...all) { this.children = all.filter((x) => x !== "" && x !== null && x !== undefined && x !== false); if (this.picks) this.picked = this.children[0]; }
  append(...all) { this.children.push(...all); }
  addEventListener(name, run) { (this.on[name] ??= []).push(run); }
  async does(name, event = {}) { for (const run of this.on[name] ?? []) await run({ preventDefault() {}, currentTarget: this, target: this, ...event }); }
  setAttribute(k, v) { this.said[k] = v; }
  removeAttribute(k) { delete this.said[k]; }
  getAttribute(k) { return this.said[k] ?? null; }
  focus() { document.activeElement = this; }
  closest() { return null; }
  querySelector() { return new Part(); }
  querySelectorAll() { return []; }
  get firstChild() { return this.children[0]; }
  reset() {}
}
export const wait = (ms = 5) => new Promise((r) => setTimeout(r, ms));

/** `open`: the market; `countries`, `find`, `lookAt`, `selling`: what the room asks and may answer late. */
export async function room({ countries = async () => ["AF", "DE"], find = async () => null, lookAt = async () => {}, selling: how = async () => "freely", publishing = 0, open = false, drafts = new Map() } = {}) {
  const parts = new Map(), $ = (sel) => {
    if (!parts.has(sel)) parts.set(sel, Object.assign(new Part(), { picks: ["#sell-country", "#sell-way", "#sell-category"].includes(sel) }));
    return parts.get(sel);
  };
  Object.assign(globalThis, {
    document: { querySelector: $, createElement: (tag) => new Part(tag), createElementNS: () => new Part(), head: new Part(), hidden: false, activeElement: null, addEventListener() {} },
    window: { scrollTo() {} }, IntersectionObserver: class { observe() {} unobserve() {} },
    Option: class { constructor(text, value) { Object.assign(this, { text, value: String(value) }); } },
  });
  const market = "../features/market/";
  const [{ look }, { selling }, { quick }, { RULES }, { categoriesOf }] = await Promise.all(["look", "sell", "quick", "rules", "logic"].map((n) => import(`${market}${n}.js`)));
  const kept = new Map([["last", JSON.stringify({ country: "DE", place: "Freiburg", way: "pick-up" })]]), published = [];
  let screen = "", ctl = null;
  const screens = {}, core = {
    store: { get: (k) => kept.get(k) ?? null, set: (k, v) => kept.set(k, v), del: (k) => kept.delete(k) },
    words: { t: (s, v = {}) => s.replace(/\{(\w+)\}/g, (_, k) => v[k]), lang: "en", locale: "en", decimal: "." },
    toast() {}, ui: { row: () => new Part(), plain: (e) => e.code ?? String(e) }, shows: (n) => (n === screen ? "on" : ""),
    task: { run() { ctl?.abort(); ctl = new AbortController(); return ctl.signal; } },
    go(n) { ctl?.abort(); screen = n; screens[n]?.(); },
  };
  let photos = 0;
  const now = {
    addPhoto: async (f) => { await wait(f.ms ?? 0); return { photo: { sha256: f.name, bytes: 1 }, data: new Uint8Array([++photos]) }; },
    lookOver: async () => null, selling: how, publish: async (offers, bytes) => { await wait(publishing); published.push({ offers, bytes }); },
    own: async () => { await wait(20); return []; }, corner: async () => null, until: async () => undefined, sales: async () => [],
  };
  const engine = async () => now;
  const store = {
    list: async () => { await wait(2); return [...drafts.values()].map((d) => structuredClone(d)).sort((a, b) => b.at - a.at); },
    keep: async (d) => { await wait(1); drafts.set(d.id, structuredClone(d)); },
    change: async (id, fn) => { await wait(1); if (drafts.has(id)) drafts.set(id, structuredClone(fn(structuredClone(drafts.get(id))))); },
    drop: async (...ids) => { for (const id of ids) drafts.delete(id); },
  };
  const ctx = {
    core, engine, home: async () => "DE", open: () => open, level: async () => null, rules: RULES, effortFee: 300, categories: categoriesOf, look: look({ ...core, engine }),
    drafts: store, countries, currency: async () => "EUR", currencyNow: () => "EUR", active() {}, lookup: () => ({ find }), asks: () => false, lookAt,
  };
  const sell = selling({ ...ctx, readCode: (then) => camera.readCode(then), taken: () => camera.taken() });
  const camera = quick({ ...ctx, blank: sell.blank, hear: sell.hear, through: sell.through, rest: sell.rest });
  Object.assign(screens, sell.render, camera.render);
  return {
    $, drafts, store, published, sell, camera, engine, go: core.go, engineIs: (other) => Object.assign(now, other), screen: () => screen,
    all: () => [...drafts.values()].sort((a, b) => a.at - b.at),
    async photo(...files) { $("#quick-pick").files = files; await $("#quick-pick").does("change"); },
    async number(n) { $("#quick-number").value = n; await $("#quick-type").does("submit"); await wait(20); },
    async on() { await $("#quick-on").does("click"); await wait(30); },
    async sellOne() { core.go("sell"); await $("#sell-kinds").does("click", { target: { closest: () => ({ dataset: { kind: "thing" } }) } }); await wait(20); },
  };
}
