// SPDX-License-Identifier: AGPL-3.0-only
// Content packages (ADR 0041): signed Markdown, checked by hash and
// signature whatever mirror sends it; the renderer never makes HTML.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync, readdirSync } from "node:fs";
import { createHash, generateKeyPairSync, sign } from "node:crypto";
import { RULES, TAG, open, shelf, checkManifest } from "../core/content.js";
import { parse, inline, render, target, words } from "../core/md.js";
import { books, entries, packed, OUT } from "../scripts/content-pack.mjs";
import { WORDS } from "../core/words.js";
import { languages } from "../features/help/index.js";

const read = (p) => readFileSync(new URL(p, import.meta.url), "utf8");
const sha = (b) => createHash("sha256").update(b).digest("hex");

// ------------------------------------------------------------ a test publisher
const pair = generateKeyPairSync("ed25519");
const PUB = Buffer.from(pair.publicKey.export({ format: "jwk" }).x, "base64url").toString("hex");
const other = generateKeyPairSync("ed25519");
const OTHER = Buffer.from(other.publicKey.export({ format: "jwk" }).x, "base64url").toString("hex");
const R = { ...RULES, publishers: [PUB], mirrors: ["a/", "https://b.example/"] };
const page = (id, text) => ({ id, title: id, sha256: sha(text), bytes: Buffer.byteLength(text), text });
const P1 = page("start", "# Start\n\nHello.");
const P2 = page("more", "# More\n\nSee [start](#start).");
function pack(version, pages = [P1, P2], { key = pair.privateKey, pub = PUB, book = "help", lang = "en" } = {}) {
  const manifest = JSON.stringify({ v: 1, book, lang, version, pages: pages.map(({ text, ...p }) => p) });
  const sig = sign(null, Buffer.from(TAG + manifest), key).toString("hex");
  return JSON.stringify({ manifest, key: pub, sig });
}
/** A fetch over mirrors given as { url: text | bytes | Error }. */
function net(files, asked = []) {
  return async (url) => {
    asked.push(url);
    const f = files[url];
    if (f instanceof Error) throw f;
    if (f === undefined) return { ok: false, status: 404 };
    const bytes = typeof f === "string" ? Buffer.from(f) : f;
    return { ok: true, headers: { get: () => String(bytes.length) }, text: async () => bytes.toString(), arrayBuffer: async () => bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.length) };
  };
}
const memStore = (box = new Map()) => ({ box, get: (k) => box.get(k) ?? null, set: (k, v) => box.set(k, v) });
const memCache = () => { const m = new Map(); return { m, get: async (k) => m.get(k) ?? null, put: async (k, v) => m.set(k, v) }; };

test("the rules of content. are those of rules/alpha.toml", () => {
  const toml = read("../../rules/alpha.toml");
  const value = (name) => new RegExp(`^\\[content\\.${name}\\]\\nvalue = (.*)$`, "m").exec(toml)[1];
  assert.deepEqual(JSON.parse(value("publishers")), RULES.publishers);
  assert.deepEqual(JSON.parse(value("mirrors")), RULES.mirrors);
  assert.deepEqual(JSON.parse(value("blocked")), RULES.blocked);
  assert.equal(Number(value("needed")), RULES.needed);
  assert.equal(Number(value("page_bytes")), RULES.pageBytes);
});

test("a package counts only signed by a publisher, unchanged, for the book asked", async () => {
  const m = await open(pack(3), "help", "en", R);
  assert.equal(m.version, 3);
  assert.equal(m.id, sha(JSON.parse(pack(3)).manifest));
  assert.deepEqual(m.pages.map((p) => p.id), ["start", "more"]);
  // another key, even one that signs well
  await assert.rejects(open(pack(3, undefined, { key: other.privateKey, pub: OTHER }), "help", "en", R), /publisher/);
  // a publisher's key named, someone else's signature
  await assert.rejects(open(pack(3, undefined, { key: other.privateKey }), "help", "en", R), /not signed by enough/);
  // one letter changed after signing
  const env = JSON.parse(pack(3));
  env.manifest = env.manifest.replace('"version":3', '"version":9');
  await assert.rejects(open(JSON.stringify(env), "help", "en", R), /not signed by enough/);
  await assert.rejects(open(pack(3), "help", "de", R), /book help in de/);
  await assert.rejects(open(pack(3, undefined, { book: "rules" }), "help", "en", R), /book help/);
  await assert.rejects(open("<html>", "help", "en", R), /not a package/);
  await assert.rejects(open(pack(3), "help", "en", { ...R, blocked: [m.id] }), /blocked/);
  const big = page("big", "x".repeat(R.pageBytes + 1));
  await assert.rejects(open(pack(1, [big]), "help", "en", R), /too big/);
  assert.throws(() => checkManifest({ v: 1, book: "help", lang: "en", version: 1, pages: [P1, P1] }, "help", "en"), /twice/);
});

test("several must sign: different publishers count, one of them twice does not", async () => {
  const two = { ...R, publishers: [PUB, OTHER], needed: 2 };
  const a = JSON.parse(pack(3)), b = JSON.parse(pack(3, undefined, { key: other.privateKey, pub: OTHER }));
  const text = (more, first = a) => JSON.stringify({ ...first, more });
  const second = { key: b.key, sig: b.sig };
  assert.equal((await open(text([second]), "help", "en", two)).version, 3);
  await assert.rejects(open(pack(3), "help", "en", two), /enough/);
  await assert.rejects(open(text([{ key: a.key, sig: a.sig }]), "help", "en", two), /enough/);
  await assert.rejects(open(text([{ key: OTHER, sig: a.sig }]), "help", "en", two), /enough/);
  await assert.rejects(open(text([second]), "help", "en", { ...two, publishers: [PUB] }), /enough/);
  // what is kept and passed on carries the signatures that count, nothing else
  const store = memStore();
  const s = shelf({ store, rules: two, cache: memCache(), fetch: net({ "a/help.en.json": text([{ key: "00", sig: "junk" }, second]) }) });
  assert.equal((await s.book("help", "en")).version, 3);
  assert.deepEqual(JSON.parse(JSON.parse(store.get("content.help.en")).text ?? store.get("content.help.en")).more, [second]);
});

test("the shelf takes the newest valid package of all mirrors and never goes back", async () => {
  const store = memStore();
  const asked = [];
  const s = shelf({ store, rules: R, cache: memCache(), fetch: net({ "a/help.en.json": pack(2), "https://b.example/help.en.json": pack(5) }, asked) });
  assert.equal((await s.book("help", "en")).version, 5);
  assert.deepEqual(asked.sort(), ["a/help.en.json", "https://b.example/help.en.json"]);
  assert.equal(JSON.parse(JSON.parse(store.get("content.help.en")).manifest).version, 5);
  // later every mirror has an older one, or a forged newer one: the kept 5 stays
  const forged = pack(9, undefined, { key: other.privateKey, pub: OTHER });
  const later = shelf({ store, rules: R, cache: memCache(), fetch: net({ "a/help.en.json": pack(4), "https://b.example/help.en.json": forged }) });
  assert.equal((await later.book("help", "en")).version, 5);
  // no mirror reachable: the kept one
  const offline = shelf({ store, rules: R, cache: memCache(), fetch: net({ "a/help.en.json": new TypeError("fetch failed") }) });
  assert.equal((await offline.book("help", "en")).version, 5);
  // nothing anywhere
  assert.equal(await shelf({ store: memStore(), rules: R, cache: memCache(), fetch: net({}) }).book("help", "en"), null);
  // a kept package the rules no longer allow (its publisher taken out) is not shown
  const gone = shelf({ store, rules: { ...R, publishers: [OTHER] }, cache: memCache(), fetch: net({}) });
  assert.equal(await gone.book("help", "en"), null);
  await assert.rejects(s.book("../x", "en"), /not a book/);
});

test("a mirror that never answers holds nobody up", { timeout: 5000 }, async () => {
  const patience = { copy: 20, none: 60 }, silent = () => new Promise(() => {});
  const web = (files, slow) => { const quick = net(files); return (url) => (url in slow ? slow[url]() : quick(url)); };
  const B = "https://b.example/help.en.json";
  // The app's own copy is there: it is shown, whatever the web does.
  const store = memStore();
  assert.equal((await shelf({ store, rules: R, patience, cache: memCache(), fetch: web({ "a/help.en.json": pack(2) }, { [B]: silent }) }).book("help", "en")).version, 2);
  // What comes late is kept for the next look.
  let answer;
  const late = shelf({ store, rules: R, patience, cache: memCache(), fetch: web({}, { [B]: () => new Promise((done) => { answer = done; }) }) });
  assert.equal((await late.book("help", "en")).version, 2);
  answer(await net({ [B]: pack(6) })(B));
  await new Promise((done) => setTimeout(done, 100));
  const offline = shelf({ store, rules: R, patience, cache: memCache(), fetch: net({}) });
  assert.equal((await offline.book("help", "en")).version, 6);
  // No copy anywhere: a slow mirror is waited for, a silent one not for ever.
  const slow = () => new Promise((done) => { setTimeout(async () => done(await net({ [B]: pack(3) })(B)), 40); });
  assert.equal((await shelf({ store: memStore(), rules: R, patience, cache: memCache(), fetch: web({}, { [B]: slow }) }).book("help", "en")).version, 3);
  assert.equal(await shelf({ store: memStore(), rules: R, patience, cache: memCache(), fetch: web({}, { "a/help.en.json": silent, [B]: silent }) }).book("help", "en"), null);
  // A page: the next mirror's turn when one is silent.
  const s = shelf({ store: memStore(), rules: R, patience, cache: memCache(), fetch: web({ [`https://b.example/${P1.sha256}`]: P1.text }, { [`a/${P1.sha256}`]: silent }) });
  assert.equal(await s.page(P1), P1.text);
});

test("a page comes from the first mirror with the right bytes and is kept on the device", async () => {
  const cache = memCache();
  const asked = [];
  const s = shelf({ store: memStore(), rules: R, cache, fetch: net({ [`a/${P1.sha256}`]: "# Start\n\nForged.", [`https://b.example/${P1.sha256}`]: P1.text }, asked) });
  assert.equal(await s.page(P1), P1.text);
  assert.deepEqual(asked, [`a/${P1.sha256}`, `https://b.example/${P1.sha256}`]);
  assert.ok(cache.m.has(P1.sha256));
  // kept: no mirror asked again
  const again = [];
  const s2 = shelf({ store: memStore(), rules: R, cache, fetch: net({}, again) });
  assert.equal(await s2.page(P1), P1.text);
  assert.deepEqual(again, []);
  await assert.rejects(s2.page(P2), /cannot be reached/);
  await assert.rejects(shelf({ store: memStore(), rules: { ...R, blocked: [P1.sha256] }, cache, fetch: net({}) }).page(P1), /not shown/);
});

test("a peer is asked only when no web space answers, and checked like any mirror", async () => {
  const asked = [];
  const peers = (books, pages = {}) => () => ({
    book: async (b, l) => { asked.push(`${b}.${l}`); return books; },
    page: async (sha, bytes) => { asked.push(sha + bytes); return pages[sha] ?? null; },
  });
  const web = (files) => ({ store: memStore(), rules: R, cache: memCache(), fetch: net(files) });
  // The web answers: no peer.
  await shelf({ ...web({ "https://b.example/help.en.json": pack(2) }), peers: peers(pack(9)) }).book("help", "en");
  assert.deepEqual(asked, []);
  // Nothing at all: the peer's, once per start.
  const s = shelf({ ...web({}), peers: peers(pack(4), { [P1.sha256]: new TextEncoder().encode(P1.text), [P2.sha256]: new TextEncoder().encode("forged") }) });
  assert.equal((await s.book("help", "en")).version, 4);
  await s.book("help", "en");
  assert.deepEqual(asked, ["help.en"]);
  assert.equal(await s.page(P1), P1.text);
  await assert.rejects(s.page(P2), /cannot be reached/);
  // The app's own copy is there: it is read at once, the peer's newer one next time.
  const own = shelf({ ...web({ "a/help.en.json": pack(3) }), peers: peers(pack(5)) });
  assert.equal((await own.book("help", "en")).version, 3);
  await new Promise((r) => setTimeout(r, 20));
  assert.equal((await own.book("help", "en")).version, 5);
  // Forged, or a peer that is gone: as if nobody had answered.
  assert.equal(await shelf({ ...web({}), peers: peers(pack(9, undefined, { key: other.privateKey, pub: OTHER })) }).book("help", "en"), null);
  const gone = { book: async () => { throw new Error("gone"); }, page: async () => { throw new Error("gone"); } };
  assert.equal(await shelf({ ...web({}), peers: () => gone }).book("help", "en"), null);
  await assert.rejects(shelf({ ...web({}), peers: () => gone }).page(P1), /cannot be reached/);
});

test("markdown: blocks and marks as a tree; HTML and scripts stay letters", () => {
  const tree = parse("# Title\n\nOne\nline.\n\n- a **b**\n- *c* and `d`\n\n1. one\n2. two\n\n> said\n\n```\n<b>x</b>\n```\n<script>alert(1)</script>");
  assert.deepEqual(tree.map((b) => b.t), ["h", "p", "ul", "ol", "quote", "pre", "p"]);
  assert.deepEqual(tree[1].kids, ["One line."]);
  assert.deepEqual(tree[2].items[0], ["a ", { t: "b", kids: ["b"] }]);
  assert.deepEqual(tree[2].items[1], [{ t: "i", kids: ["c"] }, " and ", { t: "code", text: "d" }]);
  assert.equal(tree[5].text, "<b>x</b>");
  assert.deepEqual(tree[6].kids, ["<script>alert(1)</script>"]);
  assert.deepEqual(inline("snake_case_name and _em_"), ["snake_case_name and ", { t: "i", kids: ["em"] }]);
  assert.deepEqual(inline("\\*not\\*"), ["*not*"]);
  assert.deepEqual(inline("[go](https://systr.app/)"), [{ t: "a", href: "https://systr.app/", kids: ["go"] }]);
  assert.deepEqual(inline("[page](#more)"), [{ t: "a", page: "more", kids: ["page"] }]);
  for (const bad of ["javascript:alert(1)", "http://plain.example/", "data:text/html,x", "/abs", "#Bad", "https://x\"onclick"]) {
    assert.equal(target(bad), null, bad);
    assert.deepEqual(inline(`[w](${bad})`).filter((k) => typeof k !== "string"), [], bad);
  }
  assert.equal(words(inline("a **b** `c`")), "a b c");
});

test("rendering makes only plain elements and text, never HTML", () => {
  const made = [];
  const el = (tag) => {
    const e = { tag, kids: [], attrs: {}, append: (...k) => e.kids.push(...k), replaceChildren: () => { e.kids = []; }, addEventListener: (n, fn) => { e.on = fn; } };
    for (const a of ["href", "target", "rel", "className"]) Object.defineProperty(e, a, { set: (v) => { e.attrs[a] = v; }, get: () => e.attrs[a] });
    Object.defineProperty(e, "textContent", { set: (v) => { e.kids = [String(v)]; } });
    Object.defineProperty(e, "innerHTML", { set: () => { throw new Error("innerHTML"); } });
    made.push(tag);
    return e;
  };
  const doc = { createElement: el, createTextNode: (t) => String(t) };
  const root = el("article");
  let went = null;
  render(root, "# T\n\n<img src=x onerror=alert(1)> [m](#more) [w](https://systr.app/)\n\n- x\n\n```\ncode\n```", (id) => { went = id; }, { title: true, doc });
  assert.deepEqual(new Set(made), new Set(["article", "h3", "p", "a", "ul", "li", "pre"]));
  const p = root.kids[1];
  assert.equal(p.kids[0], "<img src=x onerror=alert(1)> ");
  p.kids[1].on({ preventDefault() {} });
  assert.equal(went, "more");
  assert.equal(p.kids[3].attrs.rel, "noopener noreferrer");
  // the title heading is the screen's: left out by default
  render(root, "# T\n\nText", undefined, { doc });
  assert.deepEqual(root.kids.map((k) => k.tag), ["p"]);
  // the renderer's source sets no HTML
  assert.doesNotMatch(read("../core/md.js").replace(/\/\/.*$/gm, ""), /innerHTML|outerHTML|insertAdjacentHTML|document\.write/);
});

test("the shipped packages are signed, match texts/ and hold every page", async () => {
  const shipped = new Set(readdirSync(OUT).filter((f) => !f.startsWith(".")));
  assert.match(readFileSync(new URL("../content/.htaccess", import.meta.url), "utf8"), /Access-Control-Allow-Origin "\*"/, "a web space mirror lets other origins read");
  const want = new Set();
  for (const b of books()) {
    const name = `${b.book}.${b.lang}.json`;
    want.add(name);
    const p = packed(b.book, b.lang);
    assert.ok(p, `${name} missing: run npm run content`);
    const m = await open(JSON.stringify(p.env), b.book, b.lang);
    assert.deepEqual(m.pages, entries(b.pages), `${name} differs from texts/${b.book}/${b.lang}: run npm run content`);
    for (const pg of b.pages) {
      want.add(pg.sha256);
      assert.equal(sha(readFileSync(new URL(`../content/${pg.sha256}`, import.meta.url))), pg.sha256);
      // names only as {app}, {unit}, {units}
      const text = pg.data.toString("utf8");
      for (const n of [WORDS.app, WORDS.unit, WORDS.units]) assert.ok(!text.includes(n), `${pg.id}: writes ${n}, use {app}/{unit}/{units}`);
    }
  }
  assert.deepEqual([...shipped].sort(), [...want].sort(), "content/ holds exactly the packages and their pages");
});

test("help asks the phone's language first, then English", () => {
  assert.deepEqual(languages("de-DE"), ["de", "en"]);
  assert.deepEqual(languages("en-GB"), ["en"]);
  assert.deepEqual(languages(undefined), ["en"]);
});
