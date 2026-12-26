// SPDX-License-Identifier: AGPL-3.0-only
// From the number on a thing to its name (task 2.91, ADR 0187): a door to
// open collections. Only the number leaves the phone, never the photo, the
// place or the person, and only when somebody reads a code. While
// `app.market.lookup` of rules/app.toml is off, nobody is asked at all; the
// demo has made-up answers of its own (`played`).
//
// What a collection says belongs to it, not to us: it is not stored, not
// passed on as a list, and the offer says where its name comes from
// (`signed`). Terms, read 2026-12-26:
//   Open Food Facts and its sisters (beauty, pet food, other products): ODbL
//     1.0 for the collection, DbCL 1.0 for what is in it; name the source,
//     share changed collections alike. At most 15 questions a minute.
//   Open Library: the Internet Archive claims no rights of its own; some
//     entries may have some. At most one question a second.
import { holds, kindOf } from "./codes.js";

/** Where names come from: what is said with the offer, and the page that explains it. */
export const SOURCES = Object.freeze({
  food: Object.freeze({ name: "Open Food Facts", licence: "ODbL", page: "https://world.openfoodfacts.org/terms-of-use" }),
  book: Object.freeze({ name: "Open Library", licence: "", page: "https://openlibrary.org/developers/licensing" }),
});
/** Categories of names.js. */
const [MEDIA, OTHER] = [23, 39];
/** Longest wait for an answer; then one goes on without. */
const PATIENCE = 6000;

/** What a stranger wrote, as one plain line: no control signs, none that turn the reading direction. */
export const plainLine = (text, most) => {
  const s = typeof text === "string" ? text.normalize("NFC").replace(/[\p{Cc}\p{Cf}\p{Zl}\p{Zp}]/gu, " ").replace(/\s+/g, " ").trim() : "";
  return [...s].length > most ? `${[...s].slice(0, most - 1).join("").trimEnd()}…` : s;
};
const joined = (parts, sign) => parts.filter(Boolean).join(sign);

/** The answer of Open Food Facts → what the form takes, or null. */
export function fromFood(answer, lang, titleChars) {
  const p = answer?.product;
  if (!p || typeof p !== "object") return null;
  const name = plainLine(p[`product_name_${lang}`], 80) || plainLine(p.product_name, 80);
  if (!name) return null;
  const brand = plainLine(typeof p.brands === "string" ? p.brands.split(",")[0] : "", 40), much = plainLine(p.quantity, 20);
  const whole = brand && !name.toLowerCase().includes(brand.toLowerCase()) ? `${brand} ${name}` : name;
  return { title: plainLine(joined([whole, much], ", "), titleChars), text: "", category: OTHER, source: "food", food: !p.product_type || p.product_type === "food" };
}
/** The answer of Open Library → what the form takes, or null. */
export function fromBooks(answer, titleChars) {
  const b = answer?.docs?.[0], name = plainLine(b?.title, 80);
  if (!name) return null;
  const by = plainLine(Array.isArray(b.author_name) ? b.author_name[0] : "", 50);
  return { title: plainLine(joined([name, by], " – "), titleChars), text: "", category: MEDIA, source: "book", food: false };
}

/**
 * The door: `find(number)` → { title, text, category, source, food } or null
 * when nobody knows it. `get` = fetch; tests pass their own.
 */
export function lookup({ titleChars, get = (...a) => fetch(...a), patience = PATIENCE }) {
  async function ask(address) {
    const stop = AbortSignal.timeout(patience);
    // Nothing about the person or the app goes along: no cookies, no page it came from.
    const r = await get(address, { credentials: "omit", referrerPolicy: "no-referrer", cache: "no-store", signal: stop });
    if (r.status === 404) return null;
    if (!r.ok) throw Object.assign(new Error("market: collection"), { code: "net" });
    return r.json();
  }
  return Object.freeze({
    async find(n, lang) {
      if (!/^(\d{8}|\d{13})$/.test(n) || !holds(n)) return null;
      const kind = kindOf(n);
      if (kind === "own") return null;
      if (kind === "book") return fromBooks(await ask(`https://openlibrary.org/search.json?isbn=${n}&fields=title,author_name&limit=1`), titleChars);
      const l = /^[a-z]{2}$/.test(lang) ? lang : "en";
      // product_type=all: the sisters are asked by the collection itself.
      return fromFood(await ask(`https://world.openfoodfacts.org/api/v2/product/${n}.json?fields=product_name,product_name_${l},brands,quantity,product_type&product_type=all`), l, titleChars);
    },
  });
}

/** Made-up things with made-up numbers (952… is kept free for examples by GS1), for the demo and the tests. */
export const EXAMPLES = Object.freeze({
  9520000000011: ["Raspberry jam, 340 g", "Himbeermarmelade, 340 g", OTHER, true],
  9520000000028: ["Washing powder, 1 kg", "Waschpulver, 1 kg", OTHER, false],
  9520000000035: ["Board game “The Long Way Home”", "Brettspiel „Der lange Heimweg“", 24, false],
  9783161484100: ["The Garden Behind the House – A. Example", "Der Garten hinter dem Haus – A. Beispiel", MEDIA, false],
});
export const played = Object.freeze({
  async find(n, lang) {
    const e = Object.hasOwn(EXAMPLES, n) ? EXAMPLES[n] : null;
    return e && { title: e[lang === "de" ? 1 : 0], text: "", category: e[2], source: null, food: e[3] };
  },
});
/** Nobody is asked. */
export const silent = Object.freeze({ find: async () => null });

/** The line an offer carries whose name came from a collection. */
export const sourceLine = (source) => { const s = SOURCES[source]; return s ? joined([s.name, s.licence && `(${s.licence})`], " ") : ""; };
/**
 * The seller's words with the line about the source at their end – as long as
 * the name is still the one from there; whoever wrote a name of their own
 * owes nobody a line. `from`: { title, source } or null.
 */
export function signed(text, title, from, most) {
  const line = sourceLine(from?.source);
  if (!line) return text;
  const bare = text.split("\n").filter((l) => l.trim() !== line).join("\n").trimEnd();
  if (!title.trim() || !title.toLowerCase().includes(from.title.split(/, | – /)[0].toLowerCase())) return bare;
  return joined([[...bare].slice(0, most - line.length - 1).join(""), line], "\n");
}
