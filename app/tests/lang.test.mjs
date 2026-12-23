// SPDX-License-Identifier: AGPL-3.0-only
// The app in English and German (rule 25, task 2.60, ADR 0047): the
// language follows the phone, every text the app shows has its German
// beside the English in lang/de.json, and no screen writes English past it.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync, readdirSync, statSync, existsSync } from "node:fs";
import { choose, key, hasWords } from "../core/lang.js";
import { LANGUAGES, WORDS, t, useLanguage } from "../core/words.js";
import { allKeys, codeKeys, markupKeys, slots } from "../scripts/lang-keys.mjs";
import * as L from "../features/wallet/logic.js";
import { nextStep } from "../features/voting/trustee.js";

const here = (p) => new URL(`../${p}`, import.meta.url);
const read = (p) => readFileSync(here(p), "utf8");
const DE = JSON.parse(read("lang/de.json"));
const KEYS = await allKeys();
const filesOf = (dir) => readdirSync(here(dir)).flatMap((f) =>
  statSync(here(`${dir}/${f}`)).isDirectory() ? filesOf(`${dir}/${f}`) : f.endsWith(".js") ? [`${dir}/${f}`] : []);

test("the language follows the phone: the first one the app speaks, else English", () => {
  assert.deepEqual([...LANGUAGES], ["en", "de"]);
  assert.equal(choose(["de-DE", "en-GB"]), "de");
  assert.equal(choose(["de-AT"]), "de");
  assert.equal(choose(["fr-FR", "de-CH", "en"]), "de");
  assert.equal(choose(["en-US", "de-DE"]), "en");
  assert.equal(choose(["fr-FR"]), "en");
  assert.equal(choose([]), "en");
  assert.equal(choose(undefined), "en");
});

test("every text the app shows has its German, and the table holds nothing else", () => {
  const missing = KEYS.filter((k) => !Object.hasOwn(DE, k));
  assert.deepEqual(missing, [], "texts without German (npm run lang -- de)");
  const extra = Object.keys(DE).filter((k) => !KEYS.includes(k));
  assert.deepEqual(extra, [], "German for texts the app no longer shows");
  assert.ok(KEYS.length > 400, `only ${KEYS.length} texts found: the reader of the files lost some`);
});

test("German fills in the same {names} as the English, and is never empty", () => {
  for (const [en, de] of Object.entries(DE)) {
    assert.ok(de.trim(), `no German for "${en}"`);
    assert.deepEqual(slots(de), slots(en), `"${en}" → "${de}"`);
  }
});

test("German writes no name out: it says {app}, {unit} and {units} as the English does", () => {
  for (const de of Object.values(DE)) {
    for (const name of [WORDS.app, WORDS.unit, WORDS.units, "Capita"]) assert.ok(!new RegExp(`\\b${name}\\b`).test(de), `"${de}" writes "${name}" out`);
  }
});

test("German speaks to people as Sie, never du", () => {
  for (const de of Object.values(DE)) assert.ok(!/\b(du|dich|dir|dein\w*)\b/i.test(de), `"${de}" says du`);
});

test("t() looks a text up, fills it, and leaves English where the table has nothing", () => {
  try {
    useLanguage("de", DE);
    assert.equal(WORDS.lang, "de");
    assert.equal(WORDS.locale, "de-DE");
    assert.equal(WORDS.decimal, ",");
    assert.equal(t("To {who}", { who: "Anna" }), "An Anna");
    assert.equal(t("Open {app}"), `${WORDS.app} öffnen`);
    assert.equal(t("A text no table has"), "A text no table has");
    assert.equal(WORDS.t("Settings"), "Einstellungen", "features translate with core.words.t");
    // The screens hand their translator to the pure parts.
    assert.equal(L.describe({ kind: "in", who: "Anna" }, t), "Von Anna");
    assert.equal(nextStep({ state: "joining", out: [null], boxKeys: [null], stepEnds: 9 }, 1, null, [], 0, t).label, "Beitreten");
  } finally {
    useLanguage("en");
  }
  assert.equal(WORDS.lang, "en");
  assert.equal(t("To {who}", { who: "Anna" }), "To Anna");
  useLanguage("xx", DE);
  assert.equal(WORDS.lang, "en", "an unknown language is English");
  assert.equal(t("Settings"), "Settings");
});

test("amounts in German have a comma; the keys still take a point or a comma", () => {
  assert.equal(L.formatCents(125050), "1 250.50");
  assert.equal(L.formatCents(125050, ","), "1 250,50");
  assert.equal(L.formatCents(-5, ","), "−0,05");
  assert.equal(L.parseAmount("12,50"), 1250);
  assert.equal(L.parseAmount("12.50"), 1250);
});

test("the reader of the markup takes words and leaves names, figures, signs and addresses", () => {
  assert.equal(key("  Shows prices\n      in your currency.  "), "Shows prices in your currency.");
  assert.ok(hasWords("About {app}"));
  for (const no of ["{units}", "{initial}", "1.00 {units}", "‹", "⌫", "http://192.168.1.20:9944", "A−"]) assert.ok(!hasWords(no), no);
  assert.deepEqual(markupKeys(`<p class="x">Hello
     {app}</p><!-- <p>Not this</p> --><button aria-label="Back">‹</button><input placeholder="0.00">`), ["Hello {app}", "Back"]);
  assert.deepEqual(codeKeys(`t("A \\"b\\"") + W.t(\`C {d}\`) + select("x") + parseInt("9")`), ['A "b"', "C {d}"]);
  assert.throws(() => codeKeys("t(`Hi ${name}`)"), /cannot be looked up/);
});

test("no screen writes English past the table: texts in code go through t()", () => {
  const plain = /(?:textContent\s*\+?=|textContent:|toast\(|para\(|button\(|new Option\(|say\(|empty\(|line\()\s*(["`])\p{Lu}[^"`]*\p{Ll}/u;
  for (const f of ["core", "native", "features"].flatMap(filesOf)) {
    const code = read(f).replace(/\/\*[\s\S]*?\*\/|\/\/.*$/gm, "");
    for (const [i, line] of code.split("\n").entries()) assert.ok(!plain.test(line), `${f}:${i + 1} shows English without t(): ${line.trim()}`);
  }
});

test("the table ships and is kept offline; the built page leaves the screens to the core", () => {
  const sw = read("sw.js");
  assert.ok(sw.includes('"lang/de.json"'), "sw.js caches lang/de.json");
  assert.ok(sw.includes('"core/lang.js"'));
  const build = read("scripts/build-www.mjs");
  assert.ok(build.includes('"lang"'), "build-www ships lang/");
  assert.match(build, /outsideMain/);
});

test("help is there in German too, page for page (ADR 0041)", () => {
  const en = readdirSync(here("texts/help/en")).sort();
  assert.deepEqual(readdirSync(here("texts/help/de")).sort(), en);
  assert.ok(existsSync(here("content/help.de.json")), "the German help is packed and signed (npm run content)");
});

test("the words before the app is there exist in every language", () => {
  const texts = /const TEXTS = (\{[\s\S]*?\n {2}\});/.exec(read("opening.js"))[1];
  const said = new Function(`return ${texts}`)();
  assert.deepEqual(Object.keys(said).sort(), [...LANGUAGES].sort());
  for (const words of Object.values(said)) assert.equal(words.filter((w) => w.trim()).length, 3);
});

test("styles say start and end, not left and right: a language from right to left turns them", () => {
  const styles = ["design/css/app.css", ...readdirSync(here("features")).flatMap((f) => (statSync(here(`features/${f}`)).isDirectory() ? readdirSync(here(`features/${f}`)).filter((x) => x.endsWith(".css")).map((x) => `features/${f}/${x}`) : []))];
  assert.ok(styles.length > 3);
  for (const file of styles) {
    for (const line of read(file).split("\n")) {
      if (/^\[dir="rtl"\]/.test(line) || /\/\* *both ways/.test(line)) continue;
      const m = /(?:padding|margin|border)-(?:left|right)\b|text-align: *(?:left|right)\b|[;{ ]right: *\d/.exec(line);
      assert.equal(m, null, `${file}: ${line.trim().slice(0, 80)}`);
    }
  }
});
