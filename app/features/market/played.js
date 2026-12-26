// SPDX-License-Identifier: AGPL-3.0-only
// The library of the demo (play.js): a few made-up works, so that everybody
// can try the player and the viewer before anything can be bought. The files
// are made here when they are opened: tones, rain, a drawing, a recipe,
// pages to print, a short book. Each in the languages of the app, as in examples.js.
import { examples } from "./examples.js";

const enc = new TextEncoder();
const id = (n) => n.toString(16).padStart(64, "0");
const RATE = 11_025;

/** A WAV of `seconds`, each value from -1 to 1 by `wave(second)`. */
function wav(seconds, wave) {
  const n = Math.floor(seconds * RATE), out = new DataView(new ArrayBuffer(44 + 2 * n));
  const text = (at, s) => [...s].forEach((c, i) => out.setUint8(at + i, c.charCodeAt(0)));
  text(0, "RIFF"); out.setUint32(4, 36 + 2 * n, true); text(8, "WAVEfmt ");
  out.setUint32(16, 16, true); out.setUint16(20, 1, true); out.setUint16(22, 1, true);
  out.setUint32(24, RATE, true); out.setUint32(28, 2 * RATE, true); out.setUint16(32, 2, true); out.setUint16(34, 16, true);
  text(36, "data"); out.setUint32(40, 2 * n, true);
  for (let i = 0; i < n; i++) out.setInt16(44 + 2 * i, Math.max(-1, Math.min(1, wave(i / RATE))) * 0x7000, true);
  return out.buffer;
}
/** Soft tones, one after the other, each dying away. */
const tones = (seconds, notes, each) => wav(seconds, (s) => {
  const at = s % each, hertz = 220 * 2 ** (notes[Math.floor(s / each) % notes.length] / 12);
  return 0.35 * Math.exp(-2.2 * at) * Math.min(1, at * 80) * (Math.sin(2 * Math.PI * hertz * at) + 0.4 * Math.sin(4 * Math.PI * hertz * at));
});
const rain = (seconds) => {
  let was = 0;
  return wav(seconds, () => (was = 0.86 * was + 0.14 * (Math.random() * 2 - 1)) * 0.7);
};
/** The way the maker of drawings writes one: another does not pass the check inside a book. */
const DRAWING = `<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<svg xmlns="http://www.w3.org/2000/svg" xmlns:xlink="http://www.w3.org/1999/xlink" viewBox="0 0 400 300" width="800" height="600"><rect width="400" height="300" fill="#cfe3ee"/><path d="M0 210h400v90H0z" fill="#5b8aa3"/><path d="M150 230q60-40 130 0z" fill="#6b6257"/><path d="M196 212l8-120h22l8 120z" fill="#fff"/><path d="M200 172h30l2 22h-34zM203 122h24l1 20h-26z" fill="#c0392b"/><path d="M202 78h26v14h-26z" fill="#f6d55c"/><path d="M198 78l17-16 17 16z" fill="#39424e"/><path d="M228 80l150-26v44L228 90z" fill="#fff4c2" opacity=".7"/></svg>`;
const latin = (text) => Uint8Array.from(text, (c) => c.charCodeAt(0));
/**
 * Two pages A4 with a square to measure, sign for sign the way the safety
 * check wants a PDF (crates/capita-safe, pdf.rs `written`).
 */
function page(lang) {
  const say = { en: ["This square is 1 cm wide, the frame 10 cm.", "The second page: notes"], de: ["Dieses Quadrat ist 1 cm breit, der Rahmen 10 cm.", "Die zweite Seite: Notizen"] }, [one, two] = say[lang] ?? say.en;
  const words = (y, text) => `BT /F 13 Tf 85 ${y} Td (${text}) Tj ET`;
  const draws = [`2 w 85 600 283.46 170.08 re S 85 500 28.35 28.35 re S ${words(470, one)}`, `1 w 85 640 425 0.5 re S 85 600 425 0.5 re S 85 560 425 0.5 re S ${words(700, two)}`];
  const leaf = (n) => `<</Type/Page/Parent 2 0 R/MediaBox[0 0 595.28 841.89]/Contents ${n} 0 R/Resources<</Font<</F 7 0 R>>>>>>`;
  const parts = ["<</Type/Catalog/Pages 2 0 R>>", "<</Type/Pages/Kids[3 0 R 5 0 R]/Count 2>>", ...draws.flatMap((d, i) => [leaf(4 + 2 * i), `<</Length ${d.length}>>stream\n${d}\nendstream `]), "<</Type/Font/Subtype/Type1/BaseFont/Helvetica>>"];
  let out = "%PDF-1.4\n%\xbb\xad\xc0\xde\n";
  const at = parts.map((p, i) => { const here = out.length; out += `${i + 1} 0 obj\n${p}\nendobj\n`; return here; });
  return latin(`${out}xref\n0 8\n0000000000 65535 f \n${at.map((n) => `${String(n).padStart(10, "0")} 00000 n \n`).join("")}trailer\n<</Size 8/Root 1 0 R>>\nstartxref\n${out.length}\n%%EOF`);
}
/** An archive of `[name, text]`, nothing packed: enough for a book. */
function archive(pieces) {
  const sum = (bytes) => { let c = ~0; for (const b of bytes) { c ^= b; for (let i = 0; i < 8; i++) c = (c >>> 1) ^ (c & 1 ? 0xedb88320 : 0); } return ~c >>> 0; };
  const out = [], list = [];
  let at = 0;
  const put = (to, sizes, ...more) => { const v = new DataView(new ArrayBuffer(sizes.reduce((n, [s]) => n + s, 0))); let o = 0; for (const [s, x] of sizes) { if (s === 2) v.setUint16(o, x, true); else v.setUint32(o, x, true); o += s; } to.push(new Uint8Array(v.buffer), ...more); };
  for (const [title, text] of pieces) {
    const name = enc.encode(title), bytes = enc.encode(text), here = at;
    // version, names are UTF-8, not packed, 1 January 2026, check sum, sizes
    const same = [[2, 20], [2, 0x800], [2, 0], [2, 0], [2, 0x5c21], [4, sum(bytes)], [4, bytes.length], [4, bytes.length], [2, name.length], [2, 0]];
    put(out, [[4, 0x04034b50], ...same], name, bytes);
    put(list, [[4, 0x02014b50], [2, 20], ...same, [2, 0], [2, 0], [2, 0], [4, 0], [4, here]], name);
    at += 30 + name.length + bytes.length;
  }
  const long = list.reduce((n, b) => n + b.length, 0);
  put(list, [[4, 0x06054b50], [2, 0], [2, 0], [2, pieces.length], [2, pieces.length], [4, long], [4, at], [2, 0]]);
  const all = new Uint8Array(at + long + 22);
  let o = 0;
  for (const b of [...out, ...list]) { all.set(b, o); o += b.length; }
  return all;
}
const TALE = {
  en: ["The lighthouse keeper", "Contents", [
    ["The stairs", "There are two hundred and eleven steps, and Ada counts them every evening.", "Not because she might lose one. Because the counting keeps the wind out of her head."],
    ["The lamp", "The lamp is older than the road to the village. It wants oil, a clean glass, and somebody who stays awake.", "Ships do not wave back. That is all right."],
    ["The morning", "In the morning she writes one line into the book: <em>Clear, wind from the west, nobody lost.</em>", "Then she puts the kettle on."],
  ]],
  de: ["Der Leuchtturmwärter", "Inhalt", [
    ["Die Treppe", "Es sind zweihundertelf Stufen, und Ada zählt sie jeden Abend.", "Nicht, weil eine fehlen könnte. Das Zählen hält ihr den Wind aus dem Kopf."],
    ["Die Lampe", "Die Lampe ist älter als die Straße zum Dorf. Sie braucht Öl, ein sauberes Glas und jemanden, der wach bleibt.", "Schiffe winken nicht zurück. Das macht nichts."],
    ["Der Morgen", "Am Morgen schreibt sie eine Zeile in das Buch: <em>Klar, Wind aus West, niemand verloren.</em>", "Dann setzt sie Wasser auf."],
  ]],
};
/** A small book of three chapters with a drawing. */
function tale(lang) {
  const code = TALE[lang] ? lang : "en", [title, list, chapters] = TALE[code], names = chapters.map((_, i) => `c${i + 1}`);
  const doc = (head, body) => `<?xml version="1.0" encoding="UTF-8"?>\n<!DOCTYPE html>\n<html xmlns="http://www.w3.org/1999/xhtml" xmlns:epub="http://www.idpf.org/2007/ops" lang="${code}"><head><title>${head}</title></head><body>${body}</body></html>`;
  const item = (id, file, type, more = "") => `<item id="${id}" href="${file}" media-type="${type}"${more}/>`, page = "application/xhtml+xml";
  return archive([
    ["mimetype", "application/epub+zip"],
    ["META-INF/container.xml", `<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="book.opf" media-type="application/oebps-package+xml"/></rootfiles></container>`],
    ["book.opf", `<?xml version="1.0"?><package xmlns="http://www.idpf.org/2007/opf" version="3.0" unique-identifier="id"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:identifier id="id">capita-example</dc:identifier><dc:title>${title}</dc:title><dc:language>${code}</dc:language><meta property="dcterms:modified">2026-01-01T00:00:00Z</meta></metadata><manifest>${item("nav", "nav.xhtml", page, ' properties="nav"')}${item("pic", "tower.svg", "image/svg+xml")}${names.map((n) => item(n, `${n}.xhtml`, page)).join("")}</manifest><spine>${names.map((n) => `<itemref idref="${n}"/>`).join("")}</spine></package>`],
    ["nav.xhtml", doc(list, `<nav epub:type="toc"><h1>${list}</h1><ol>${chapters.map(([head], i) => `<li><a href="${names[i]}.xhtml">${head}</a></li>`).join("")}</ol></nav>`)],
    ["tower.svg", DRAWING],
    ...chapters.map(([head, ...lines], i) => [`${names[i]}.xhtml`, doc(head, `<h1>${head}</h1>${i ? "" : `<p><img src="tower.svg" alt="${title}"/></p>`}${lines.map((l) => `<p>${l}</p>`).join("")}`)]),
  ]);
}
const RECIPE = {
  en: "Soup for four\n\nTwo onions, three carrots, a leek, four potatoes, a spoon of oil, a litre and a half of water, salt, a bay leaf.\n\nCut everything small. Let the onions turn soft in the oil, slowly, ten minutes. Then the carrots and the leek, five minutes more. Water, potatoes, salt, bay leaf: half an hour on a small flame.\n\nMash a quarter of it with a fork and stir it back in. It is better the next day.\n",
  de: "Suppe für vier\n\nZwei Zwiebeln, drei Möhren, eine Stange Lauch, vier Kartoffeln, ein Löffel Öl, anderthalb Liter Wasser, Salz, ein Lorbeerblatt.\n\nAlles klein schneiden. Die Zwiebeln im Öl langsam weich werden lassen, zehn Minuten. Dann die Möhren und den Lauch, noch fünf Minuten. Wasser, Kartoffeln, Salz, Lorbeerblatt: eine halbe Stunde auf kleiner Flamme.\n\nEin Viertel davon mit der Gabel zerdrücken und wieder unterrühren. Am nächsten Tag schmeckt sie besser.\n",
};

/** [number, category, ending, what is in it, { en: title, de: title }, chapters] */
const WORKS = [
  [31, 2, "wav", () => tones(45, [0, 3, 7, 12, 10, 7], 1.5), { en: "The lighthouse keeper, read aloud", de: "Der Leuchtturmwärter, vorgelesen" }, { en: ["The stairs", "The lamp", "The morning"], de: ["Die Treppe", "Die Lampe", "Der Morgen"] }],
  [32, 3, "svg", () => DRAWING, { en: "Lighthouse, a drawing", de: "Leuchtturm, eine Zeichnung" }],
  [33, 2, "txt", () => null, { en: "Soup for four, a recipe", de: "Suppe für vier, ein Rezept" }],
  [7, 6, "pdf", page, null],
  [34, 2, "epub", tale, { en: "The lighthouse keeper, a short book", de: "Der Leuchtturmwärter, ein kurzes Buch" }],
];
const SONGS = { 2: () => tones(30, [0, 7, 4, 12, 9, 7, 4, 2], 0.9), 5: () => rain(20) };
const BUNDLE = 8;

/** { works, tickets } as `library()` of the engine gives them, in the language of the app. */
export function madeUp(lang, now) {
  const say = (x) => x?.[lang] ?? x?.en, day = Math.floor(now / 86_400), offers = new Map(examples(lang, day).map((f) => [f.offer.id, f.offer]));
  const base = { at: now - 86_400, here: true, key: true, nr: 1, from: null, lang, bytes: 600_000, seller: "e2".repeat(32) };
  const bundle = offers.get(id(BUNDLE));
  return {
    works: [
      ...bundle.parts.map((item, i) => ({ ...base, order: id(700), item, nr: i + 1, title: offers.get(item).title, category: 1, from: bundle.title, ending: "wav" })),
      ...WORKS.map(([n, category, ending, , title]) => ({ ...base, order: id(700 + n), item: id(n), title: say(title) ?? offers.get(id(n)).title, category, ending })),
    ],
    tickets: [{ order: id(799), seller: "e2".repeat(32), at: now - 3600, offer: { ...bundle, id: id(799), title: { en: "An hour at the harbour", de: "Eine Stunde am Hafen" }[lang] ?? "An hour at the harbour", parts: [], ticket: 60, price: 10 } }],
    elsewhere: 0,
  };
}
/** What a work of `madeUp` holds: { bytes, chapters }, or null. */
export function contentOf(item, lang) {
  const n = parseInt(item, 16);
  if (SONGS[n]) return { bytes: SONGS[n](), chapters: [] };
  const work = WORKS.find(([m]) => m === n);
  if (!work) return null;
  const [, , ending, make, , chapters] = work, titles = chapters?.[lang] ?? chapters?.en ?? [];
  return { bytes: ending === "txt" ? enc.encode(RECIPE[lang] ?? RECIPE.en) : make(lang), chapters: titles.map((title, i) => ({ title, at: 15_000 * i })) };
}
export const songsOf = (lang, now) => examples(lang, Math.floor(now / 86_400)).filter((f) => SONGS[parseInt(f.offer.id, 16)]).map((f) => ({ ...f, pieces: 3 }));
