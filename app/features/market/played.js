// SPDX-License-Identifier: AGPL-3.0-only
// The library of the demo (play.js): a few made-up works, so that everybody
// can try the player and the viewer before anything can be bought. The files
// are made here when they are opened: tones, rain, a drawing, a recipe, a
// page to print. Each in the languages of the app, as in examples.js.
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
const DRAWING = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 400 300" width="800" height="600"><rect width="400" height="300" fill="#cfe3ee"/><path d="M0 210h400v90H0z" fill="#5b8aa3"/><path d="M150 230q60-40 130 0z" fill="#6b6257"/><path d="M196 212l8-120h22l8 120z" fill="#fff"/><path d="M200 172h30l2 22h-34zM203 122h24l1 20h-26z" fill="#c0392b"/><path d="M202 78h26v14h-26z" fill="#f6d55c"/><path d="M198 78l17-16 17 16z" fill="#39424e"/><path d="M228 80l150-26v44L228 90z" fill="#fff4c2" opacity=".7"/></svg>`;
/** One page A4 with a square to measure. */
function page() {
  const draw = "2 w 85 600 283.46 170.08 re S 85 500 28.35 28.35 re S", parts = ["<</Type/Catalog/Pages 2 0 R>>", "<</Type/Pages/Kids[3 0 R]/Count 1>>", "<</Type/Page/Parent 2 0 R/MediaBox[0 0 595.28 841.89]/Contents 4 0 R/Resources<<>>>>", `<</Length ${draw.length}>>stream\n${draw}\nendstream`];
  let out = "%PDF-1.4\n";
  const at = parts.map((p, i) => { const here = out.length; out += `${i + 1} 0 obj${p}endobj\n`; return here; });
  const end = out.length;
  return `${out}xref\n0 5\n0000000000 65535 f \n${at.map((n) => `${String(n).padStart(10, "0")} 00000 n \n`).join("")}trailer<</Size 5/Root 1 0 R>>\nstartxref\n${end}\n%%EOF\n`;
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
];
const SONGS = { 2: () => tones(30, [0, 7, 4, 12, 9, 7, 4, 2], 0.9), 5: () => rain(20) };
const BUNDLE = 8;

/** { works, tickets } as `library()` of the engine gives them, in the language of the app. */
export function madeUp(lang, now) {
  const say = (x) => x?.[lang] ?? x?.en, day = Math.floor(now / 86_400), offers = new Map(examples(lang, day).map((f) => [f.offer.id, f.offer]));
  const base = { at: now - 86_400, here: true, key: true, nr: 1, from: null, lang, bytes: 600_000 };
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
  return { bytes: ending === "txt" ? enc.encode(RECIPE[lang] ?? RECIPE.en) : make(), chapters: titles.map((title, i) => ({ title, at: 15_000 * i })) };
}
export const songsOf = (lang, now) => examples(lang, Math.floor(now / 86_400)).filter((f) => SONGS[parseInt(f.offer.id, 16)]).map((f) => ({ ...f, pieces: 3 }));
