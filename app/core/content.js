// SPDX-License-Identifier: AGPL-3.0-only
// Texts as signed Markdown packages (rules diary 43, owner O117, ADR 0041):
// help, rule explanations, translations. A "book" in one language is a
// package: a manifest that names each page by its SHA-256, signed with a
// publisher's Ed25519 key. Mirrors serve the package as <book>.<lang>.json
// and each page under its hash; any web space, node or laptop serving the
// same folder is a mirror. The place decides nothing: the app takes a
// package only with a publisher's valid signature and a higher version than
// it has, and a page only with the hash the package names. Pages are
// fetched when someone opens them and kept on the device (by hash, so they
// never go stale). Markdown only, shown by core/md.js – never HTML.

import { verify } from "../chain/ed25519.js";

/** The rules of namespace `content.` as in rules/alpha.toml; tests/content.test.mjs fails when they differ. */
export const RULES = Object.freeze({
  /** `content.publishers`: Ed25519 keys whose packages count. */
  publishers: Object.freeze(["2c9e0709a199d579e52fbbbf26ea626df38c3da5fc571ee90080a6394fa71240"]),
  /** `content.needed`: how many different ones must have signed. */
  needed: 1,
  /** `content.mirrors`: asked in this order; a path of the app's own origin or https://. */
  mirrors: Object.freeze(["content/", "https://capitamoney.github.io/capita-money/content/"]),
  /** `content.blocked`: SHA-256 of pages and packages never shown. */
  blocked: Object.freeze([]),
  /** `content.page_bytes`: largest page taken from a mirror. */
  pageBytes: 65536,
});

/** What a publisher signs: this tag, then the manifest's bytes as sent. */
export const TAG = "capita/content/v1\n";

const enc = new TextEncoder();
const HEX64 = /^[0-9a-f]{64}$/;
const PAGE_ID = /^[a-z][a-z0-9-]*$/;
export const LANG = /^[a-z]{2,3}$/;
export const hex = (b) => Array.from(b, (x) => x.toString(16).padStart(2, "0")).join("");
export const fromHex = (h) => Uint8Array.from(h.match(/../g) ?? [], (x) => parseInt(x, 16));
export const sha256Hex = async (bytes) => hex(new Uint8Array(await crypto.subtle.digest("SHA-256", bytes)));
/** The bytes a package's signature covers. */
export const signed = (manifest) => enc.encode(TAG + manifest);

/** How many signatures are looked at, as in crates/capita-signers. */
const MOST = 64;

/**
 * The signatures of a package that count: from different publishers, valid
 * (ADR 0102). `key` and `sig` are the first, `more` the further ones.
 */
export async function counting(env, rules = RULES) {
  const seen = new Set(), out = [];
  for (const s of [{ key: env.key, sig: env.sig }, ...(Array.isArray(env.more) ? env.more : [])].slice(0, MOST)) {
    if (!HEX64.test(s?.key ?? "") || !/^[0-9a-f]{128}$/.test(s.sig ?? "")) continue;
    if (!rules.publishers.includes(s.key) || seen.has(s.key)) continue;
    if (!(await verify(fromHex(s.key), fromHex(s.sig), signed(env.manifest)))) continue;
    seen.add(s.key);
    out.push({ key: s.key, sig: s.sig });
  }
  return out;
}
/** A package's text with the signatures in `list` and nothing else. */
export const packageText = (manifest, [first, ...more], space) => JSON.stringify({ manifest, ...first, ...(more.length ? { more } : {}) }, null, space);

const no = (why) => { throw new Error(why); };

/** Throws with a plain reason unless `m` is a manifest of `book` in `lang` within the rules. */
export function checkManifest(m, book, lang, rules = RULES) {
  if (!m || m.v !== 1) no("not a package of this kind");
  if (m.book !== book || m.lang !== lang) no(`not the book ${book} in ${lang}`);
  if (!Number.isSafeInteger(m.version) || m.version < 1) no("no version");
  if (!Array.isArray(m.pages) || !m.pages.length) no("no pages");
  const ids = new Set();
  for (const p of m.pages) {
    if (!PAGE_ID.test(p?.id ?? "") || ids.has(p.id)) no(`page "${p?.id}": no name, or named twice`);
    ids.add(p.id);
    if (typeof p.title !== "string" || !p.title || p.title.length > 120) no(`page ${p.id}: no title`);
    if (!HEX64.test(p.sha256 ?? "")) no(`page ${p.id}: no hash`);
    if (!Number.isSafeInteger(p.bytes) || p.bytes < 1 || p.bytes > rules.pageBytes) no(`page ${p.id}: too big`);
  }
}

/**
 * A package as a mirror sent it (text) → its manifest plus `id`, the
 * SHA-256 of the manifest. Throws with a plain reason if it is not one the
 * rules let through.
 */
export async function open(text, book, lang, rules = RULES) {
  let env;
  try { env = JSON.parse(text); } catch { no("not a package"); }
  if (typeof env?.manifest !== "string" || !HEX64.test(env.key ?? "") || !/^[0-9a-f]{128}$/.test(env.sig ?? "")) no("not a package");
  const signatures = await counting(env, rules);
  if (!(signatures.length >= Math.max(1, rules.needed))) no("not signed by enough publishers");
  const id = await sha256Hex(enc.encode(env.manifest));
  if (rules.blocked.includes(id)) no("blocked");
  let m;
  try { m = JSON.parse(env.manifest); } catch { no("not a package"); }
  checkManifest(m, book, lang, rules);
  return Object.freeze({ ...m, id });
}

/** Where pages are kept on the device: the browser's cache, else memory. */
export function deviceCache(name = "capita-content") {
  const mem = new Map();
  const url = (sha) => new URL(`capita-content/${sha}`, globalThis.location?.href ?? "https://app.invalid/").href;
  const box = () => globalThis.caches?.open(name);
  return {
    async get(sha) {
      try { const r = await (await box())?.match(url(sha)); if (r) return new Uint8Array(await r.arrayBuffer()); } catch { /* memory */ }
      return mem.get(sha) ?? null;
    },
    async put(sha, bytes) {
      mem.set(sha, bytes);
      try { await (await box())?.put(url(sha), new Response(bytes)); } catch { /* memory keeps it */ }
    },
  };
}

/** How long a place may keep somebody waiting: with a copy to read, and with none (ms). */
export const PATIENCE = Object.freeze({ copy: 2000, none: 15000 });
/** What `promise` gives, or null when it takes longer than `ms`. */
async function within(ms, promise) {
  let timer;
  try {
    return await Promise.race([promise, new Promise((done) => { timer = setTimeout(done, ms, null); })]);
  } finally { clearTimeout(timer); }
}

/**
 * The shelf: books fetched from the mirrors, checked, kept.
 *   store    get/set (the core's storage): the newest package per book
 *   fetch    the browser's fetch (tests give their own)
 *   cache    deviceCache() or one with get/put
 *   peers()  other devices to ask when the web's mirrors do not answer
 *            (ADR 0055), or null: { book(book, lang) → text, page(sha256,
 *            bytes) → bytes }, both null for "has it not"
 *   patience PATIENCE (tests give their own)
 */
export function shelf({ peers = () => null, store, fetch = (...a) => globalThis.fetch(...a), cache = deviceCache(), rules = RULES, patience = PATIENCE }) {
  const askedPeers = new Set();
  const keyOf = (book, lang) => `content.${book}.${lang}`;
  /** Opened, and its text with nothing in it but what counts; null if it does not hold. */
  async function tryOpen(text, book, lang) {
    if (!text) return null;
    try {
      const m = await open(text, book, lang, rules), env = JSON.parse(text);
      return { m, text: packageText(env.manifest, await counting(env, rules)) };
    } catch { return null; }
  }
  async function ask(url) {
    try {
      const r = await fetch(url, { cache: "no-cache" });
      return r.ok ? await r.text() : null;
    } catch { return null; }
  }
  return Object.freeze({
    /**
     * The newest package of `book` in `lang` among the one kept and what
     * every mirror answers; null if there is none. A mirror with an older
     * version, a bad signature or another publisher's text changes nothing.
     * A mirror that does not answer holds nobody up who has a copy to read:
     * what it says later is kept for the next look.
     */
    async book(book, lang) {
      if (!PAGE_ID.test(book) || !LANG.test(lang)) no("not a book");
      const kept = await tryOpen(store.get(keyOf(book, lang)), book, lang);
      const answers = rules.mirrors.map(() => null);
      const asks = rules.mirrors.map((m, i) => ask(`${m}${book}.${lang}.json`).then((t) => tryOpen(t, book, lang)).then((a) => { answers[i] = a; return a; }));
      const all = Promise.all(asks);
      if (!(await within(patience.copy, all)) && !kept && !answers.some(Boolean)) {
        // Nothing to read yet: the first that has the book will do.
        await within(patience.none, new Promise((done) => { for (const a of asks) a.then((x) => x && done(x)); all.then(done); }));
      }
      const newest = (list, first) => list.reduce((best, a) => (a && (!best || a.m.version > best.m.version) ? a : best), first);
      let best = newest(answers, kept);
      if (best && best !== kept) store.set(keyOf(book, lang), best.text);
      const now = best;
      all.then(async (list) => {
        const later = newest(list, now);
        if (later === now) return;
        const held = await tryOpen(store.get(keyOf(book, lang)), book, lang); // meanwhile somebody may have looked again
        if (!held || later.m.version > held.m.version) store.set(keyOf(book, lang), later.text);
      }).catch(() => {});
      // No web space gave this book – the app's own copy may be old: a
      // peer's then, once per start. With a copy to read nobody waits for
      // it; the next look has it.
      const web = rules.mirrors.some((m, i) => /^https:/.test(m) && answers[i]);
      if (!web && peers() && !askedPeers.has(keyOf(book, lang))) {
        askedPeers.add(keyOf(book, lang));
        const theirs = peers().book(book, lang).then((text) => tryOpen(text, book, lang)).catch(() => null).then(async (a) => {
          // Meanwhile somebody may have looked again.
          const now = (await tryOpen(store.get(keyOf(book, lang)), book, lang)) ?? best;
          if (!a || (now && a.m.version <= now.m.version)) return now;
          store.set(keyOf(book, lang), a.text);
          return a;
        });
        if (!best) best = await theirs;
      }
      return best?.m ?? null;
    },
    /** The Markdown of a page of a manifest: from the device, else the first mirror that has the right bytes. */
    async page(page) {
      if (!HEX64.test(page?.sha256 ?? "") || rules.blocked.includes(page.sha256)) no("this page is not shown");
      const right = async (b) => b && b.length === page.bytes && (await sha256Hex(b)) === page.sha256;
      const read = (b) => new TextDecoder("utf-8", { fatal: true }).decode(b);
      const own = await cache.get(page.sha256);
      if (await right(own)) return read(own);
      for (const m of rules.mirrors) {
        try {
          const b = await within(patience.none, (async () => {
            const r = await fetch(`${m}${page.sha256}`);
            if (!r.ok || Number(r.headers?.get?.("content-length") ?? 0) > rules.pageBytes) return null;
            return new Uint8Array(await r.arrayBuffer());
          })());
          if (!(await right(b))) continue;
          const text = read(b);
          await cache.put(page.sha256, b);
          return text;
        } catch { /* the next mirror */ }
      }
      const theirs = await peers()?.page(page.sha256, page.bytes).catch(() => null);
      if (await right(theirs)) {
        const text = read(theirs);
        await cache.put(page.sha256, theirs);
        return text;
      }
      no("This page cannot be reached now.");
    },
  });
}
