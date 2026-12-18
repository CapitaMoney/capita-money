// SPDX-License-Identifier: AGPL-3.0-only
// The app's name and the unit's name are set once (core/words.js, rule 34,
// task 2.62): no text writes them out, and the shells say the same name.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync, readdirSync } from "node:fs";
import { WORDS, fill } from "../core/words.js";

const read = (p) => readFileSync(new URL(p, import.meta.url), "utf8");

test("fill puts the names in and leaves other braces alone", () => {
  assert.equal(fill("Open {app}: 2.00 {units}, one {unit}"), `Open ${WORDS.app}: 2.00 ${WORDS.units}, one ${WORDS.unit}`);
  assert.equal(fill("{initial}"), WORDS.app[0]);
  assert.equal(WORDS.fill("{units}"), WORDS.units, "features fill texts with core.words");
  assert.equal(fill("{x} ${y}"), "{x} ${y}");
});

test("the Android and iPhone shells carry the app's name from words.js", () => {
  assert.equal(JSON.parse(read("../capacitor.config.json")).appName, WORDS.app);
  const strings = read("../android/app/src/main/res/values/strings.xml");
  assert.ok(strings.includes(`<string name="app_name">${WORDS.app}</string>`), "android app_name");
  assert.ok(strings.includes(`<string name="title_activity_main">${WORDS.app}</string>`), "android title");
  assert.match(read("../ios/App/App/Info.plist"), new RegExp(`<key>CFBundleDisplayName</key>\\s*<string>${WORDS.app}</string>`));
});

test("no text writes a name out: what people read says {app} or {units}", () => {
  // The old name in what people read; code names (toCapita, the chain's pallet
  // "Capita", the shells' plugins) and comments are not read by anyone.
  const files = ["../index.html", "../manifest.webmanifest",
    ...["core", "native", ...readdirSync(new URL("../features/", import.meta.url)).filter((d) => !d.includes(".")).map((d) => `features/${d}`)]
      .flatMap((d) => readdirSync(new URL(`../${d}/`, import.meta.url)).filter((f) => f.endsWith(".js")).map((f) => `../${d}/${f}`))];
  for (const f of files.filter((f) => !f.endsWith("core/words.js"))) {
    const text = read(f).replace(/\/\*[\s\S]*?\*\/|<!--[\s\S]*?-->|\/\/.*$/gm, "");
    for (const s of text.match(/"[^"\n]*"|`[^`]*`|>[^<]+</g) ?? []) {
      for (const name of ["Capita", WORDS.app, WORDS.units]) {
        assert.ok(!new RegExp(`\\b${name}\\b(?!\\w*[.(])`).test(s) || /Plugins|mapKey|prefix\(/.test(s), `${f}: ${s.slice(0, 80)} writes "${name}" out`);
      }
    }
  }
});

test("what features read of core.words is there (W.app, W.units, W.fill …)", () => {
  for (const d of readdirSync(new URL("../features/", import.meta.url)).filter((d) => !d.includes("."))) {
    for (const f of readdirSync(new URL(`../features/${d}/`, import.meta.url)).filter((f) => f.endsWith(".js"))) {
      for (const [, key] of read(`../features/${d}/${f}`).matchAll(/\bW\.(\w+)/g)) {
        assert.ok(key in WORDS, `features/${d}/${f} reads W.${key}, which core.words does not have`);
      }
    }
  }
});
