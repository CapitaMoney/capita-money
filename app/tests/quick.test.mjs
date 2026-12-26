// SPDX-License-Identifier: AGPL-3.0-only
// Filling the shelf quickly (task 2.91, ADR 0187), without a browser: what
// the camera found goes only where nothing stands, two photos of one thing
// become one, names to tap, what the open collections are asked and what of
// their answers is taken, and the shipped picture model through its door.
// The screens themselves: tests/access/market.mjs. Numbers: codes.test.mjs.
import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { NOTHING, add, kindFrom, together } from "../features/market/quick.js";
import { EXAMPLES, SOURCES, fromBooks, fromFood, lookup, plainLine, played, signed, silent, sourceLine } from "../features/market/lookup.js";
import { STATES_OF_THINGS, THINGS, categoryOf, like, stateIn, withState } from "../features/market/things.js";
import { CATEGORIES } from "../features/market/names.js";
import { door, looked, wordsOf } from "../features/market/picture-worker.js";
import { holds } from "../features/market/codes.js";
import { RULES } from "../features/market/rules.js";

const at = (p) => readFileSync(new URL(p, import.meta.url));
const DE = JSON.parse(at("../lang/de.json"));
const en = (s) => s, de = (s) => DE[s] ?? s;
const FORM = { kind: "thing", category: 39, title: "", text: "", price: null, photos: [], gift: false };
const draft = (form = {}, more = {}) => ({ id: "a", at: 1, form: { ...FORM, ...form }, data: [], more: { ...NOTHING, ...more } });
const pic = (n) => ({ photo: { sha256: String(n), bytes: 3 }, data: new Uint8Array([n]) });

test("what was found goes only where nothing stands yet", () => {
  const jam = add(draft(), { title: "Jam, 340 g", category: 39, source: "food", food: true }, en, RULES);
  assert.deepEqual([jam.form.title, jam.more.from, jam.more.food], ["Jam, 340 g", { title: "Jam, 340 g", source: "food" }, true]);
  const own = add(draft({ title: "My jam" }), { title: "Jam, 340 g", category: 39, source: "food" }, en, RULES);
  assert.deepEqual([own.form.title, own.more.from], ["My jam", null], "a name somebody typed stays, and owes nobody a line");
  const chosen = add(draft({ category: 27 }, { chosen: true }), { near: [["Kettle", 20, 0.9]] }, en, RULES);
  assert.equal(chosen.form.category, 27);
  assert.equal(add(draft(), { near: [["Kettle", 20, 0.3], ["Pot", 20, 0.3], ["Phone", 22, 0.35]] }, en, RULES).form.category, 20, "two kettles outweigh a phone");
  assert.equal(add(draft(), { near: [["Kettle", 20, 0.2], ["Phone", 22, 0.1]] }, en, RULES).form.category, 39, "unsure: other things");
  assert.deepEqual(kindFrom([]), [null, 0]);
  const near = Array.from({ length: 12 }, (_, i) => [`x${i}`, 20, 0.01]);
  assert.equal(add(draft(), { near }, en, RULES).more.near.length, 6);
});

test("a book is known by its number, before anybody is asked", () => {
  const book = add(draft(), { number: "9783161484100" }, en, RULES);
  assert.deepEqual([book.form.category, book.form.text, book.more.number], [23, "ISBN 9783161484100", "9783161484100"]);
  const named = add(book, { title: "A Garden – A. Example", category: 23, source: "book" }, en, RULES);
  assert.equal(named.form.title, "A Garden – A. Example");
  assert.equal(add(named, { near: [["Mirror", 20, 0.9]] }, en, RULES).form.category, 23, "the photo of its cover changes nothing");
  assert.equal(add(book, { number: "4006381333931" }, en, RULES).more.number, "9783161484100", "the first number stays");
});

test("photos: each once, no more than an offer may have; two of one thing become one", () => {
  let d = draft();
  for (let k = 0; k < 12; k++) d = add(add(d, pic(k), en, RULES), pic(k), en, RULES);
  assert.equal(d.form.photos.length, RULES.photos);
  assert.equal(d.data.length, RULES.photos);
  const front = add(draft(), pic(1), en, RULES), back = add(add({ ...draft(), id: "b" }, pic(2), en, RULES), { number: "9520000000011" }, en, RULES);
  const named = add(back, { title: "Jam", category: 39, source: "food", food: true }, en, RULES), both = together(front, named, en, RULES);
  assert.deepEqual([both.id, both.form.photos.map((p) => p.sha256), both.data.length, both.more.number, both.form.title, both.more.from.source, both.more.food], ["a", ["1", "2"], 2, "9520000000011", "Jam", "food", true]);
  assert.equal(together({ ...front, form: { ...front.form, title: "Honey" } }, named, en, RULES).form.title, "Honey");
  assert.equal(together(front, { id: "old", form: { ...FORM, photos: [] }, data: [] }, en, RULES).id, "a", "a draft of before the camera");
});

test("names to tap: each of a category there is, once, in both languages", () => {
  const all = Object.values(THINGS).flat();
  assert.equal(new Set(all).size, all.length);
  for (const c of Object.keys(THINGS)) assert.equal(CATEGORIES[c][0], "thing", c);
  assert.deepEqual(Object.keys(THINGS), Object.keys(CATEGORIES).filter((c) => CATEGORIES[c][0] === "thing"));
  const german = all.map(de);
  assert.equal(new Set(german).size, german.length, "two things with one German name");
  assert.deepEqual(like("wass", de), [{ name: "Wasserkocher", category: 20 }]);
  assert.deepEqual(like("ha", en).slice(0, 2).map((x) => x.name), ["Hat", "Hairdryer"], "those that begin with it first");
  assert.ok(like("child", en).length > 1 && like("child", en).every((x) => /child/i.test(x.name)));
  assert.deepEqual(like("k", en), []);
  assert.deepEqual(like("Kettle", en), [], "typed to the end: nothing more to say");
  assert.ok(like("s", de).length === 0 && like("sch", de).length === 6);
  assert.equal(categoryOf("Old kettle, blue", en), 20);
  assert.equal(categoryOf("Blauer Fahrradhelm für Kinder", de), 26);
  assert.equal(categoryOf("Children's shoes, size 30", en), 24, "the longer name counts, not the shoes");
  assert.equal(categoryOf("Something", en), null);
});

test("the state is one line of the text, exchanged and taken away", () => {
  const states = STATES_OF_THINGS.map(de), text = withState("Blau.\nMit Deckel.", states[1], states);
  assert.equal(text, "Gut, gebraucht\nBlau.\nMit Deckel.");
  assert.equal(stateIn(text, states), states[1]);
  assert.equal(withState(text, states[0], states), "Wie neu\nBlau.\nMit Deckel.");
  assert.equal(withState(text, "", states), "Blau.\nMit Deckel.");
  assert.equal(stateIn("Wie neu ist es nicht", states), null);
  assert.equal(withState("", states[2], states), states[2]);
});

test("only the number leaves the phone, and only one that is a number", async () => {
  const asked = [], answers = { "world.openfoodfacts.org": { product: { product_name: "Raspberry jam", product_name_de: "Himbeermarmelade", brands: "Example, Other", quantity: "340 g", product_type: "food" } }, "openlibrary.org": { docs: [{ title: "The Garden", author_name: ["A. Example", "B."] }] } };
  const get = async (address, how) => { asked.push([address, how]); return { ok: true, status: 200, json: async () => answers[new URL(address).hostname] }; };
  const door = lookup({ titleChars: RULES.titleChars, get });
  assert.deepEqual(await door.find("4006381333931", "de"), { title: "Example Himbeermarmelade, 340 g", text: "", category: 39, source: "food", food: true });
  assert.deepEqual(await door.find("9783161484100", "de"), { title: "The Garden – A. Example", text: "", category: 23, source: "book", food: false });
  assert.equal(asked.length, 2);
  for (const [address, how] of asked) {
    assert.match(address, /^https:\/\/(world\.openfoodfacts\.org|openlibrary\.org)\//);
    assert.deepEqual([how.credentials, how.referrerPolicy, how.method, how.body, how.headers], ["omit", "no-referrer", undefined, undefined, undefined]);
  }
  for (const no of ["2012345678900", "4006381333932", "hello", "../../x", ""]) assert.equal(await door.find(no, "de"), null, no);
  await door.find("96385074", "xx&evil=1");
  assert.ok(!asked[2][0].includes("evil"));
  assert.equal(asked.length, 3, "numbers of a shop's own, and what is none, are asked of nobody");
  const with404 = lookup({ titleChars: 80, get: async () => ({ ok: false, status: 404 }) });
  assert.equal(await with404.find("4006381333931", "de"), null);
  await assert.rejects(() => lookup({ titleChars: 80, get: async () => ({ ok: false, status: 429 }) }).find("4006381333931", "de"), { code: "net" });
  assert.equal(await silent.find("4006381333931"), null);
});

test("what strangers wrote into a collection comes in as one plain, short line", () => {
  const RTL = "\u202e", bad = { product: { product_name: `Jam${RTL}\u0000\n<img src=x onerror=alert(1)>\u200b`, brands: { a: 1 }, quantity: 5 } };
  assert.equal(fromFood(bad, "de", 80).title, "Jam <img src=x onerror=alert(1)>");
  assert.equal([...fromFood({ product: { product_name: "x".repeat(5000) } }, "de", 80).title].length, 80);
  for (const no of [null, {}, { product: null }, { product: { product_name: "" } }, { product: { product_name: 7 } }, { product: "x" }, []]) assert.equal(fromFood(no, "de", 80), null);
  for (const no of [null, {}, { docs: [] }, { docs: [{}] }, { docs: [{ title: ["x"] }] }]) assert.equal(fromBooks(no, 80), null);
  assert.equal(plainLine("a\u2028b\tc", 80), "a b c");
});

test("an offer says whose name it carries, as long as it carries it", () => {
  const from = { title: "Example Jam, 340 g", source: "food" }, line = "Open Food Facts (ODbL)";
  assert.equal(sourceLine("food"), line);
  assert.equal(signed("Good, was used", "Example Jam, 340 g", from, 4000), `Good, was used\n${line}`);
  assert.equal(signed(`Good\n${line}`, "Example jam, open", from, 4000), `Good\n${line}`, "once, however often it is kept");
  assert.equal(signed(`Good\n${line}`, "My own jam", from, 4000), "Good");
  assert.equal(signed("Good", "Jam", null, 4000), "Good");
  const long = signed("x".repeat(4000), "Example Jam", from, 4000);
  assert.ok(long.length === 4000 && long.endsWith(`\n${line}`));
  for (const s of Object.values(SOURCES)) assert.match(s.page, /^https:\/\//);
});

test("the demo's things are made up, with numbers kept free for examples", async () => {
  for (const [n, [title, german, category]] of Object.entries(EXAMPLES)) {
    assert.ok(holds(n) && /^(952|9783161484100)/.test(n), n);
    assert.equal(CATEGORIES[category][0], "thing");
    assert.equal((await played.find(n, "de")).title, german);
    assert.equal((await played.find(n, "en")).title, title);
    assert.equal((await played.find(n, "en")).source, null, "no collection is named that was not asked");
  }
  assert.equal(await played.find("4006381333931", "de"), null);
  assert.equal(await played.find("toString", "de"), null);
});

test("the shipped picture model answers through its door with words of the list", async () => {
  const file = (n) => new Uint8Array(at(`../features/market/${n}`));
  const { instance } = await WebAssembly.instantiate(file("picture.wasm"), {}), call = door(instance.exports), words = wordsOf(file("picture.words"));
  const known = new Map(Object.entries(THINGS).flatMap(([c, list]) => list.map((w) => [w, Number(c)])));
  for (const [w, c] of words) assert.equal(known.get(w), c, `${w}: not in things.js as category ${c} – run tools/picture-model/make.py`);
  assert.ok(words.length > 120);
  assert.throws(() => call(2, new Uint8Array(224 * 224 * 4)), /operation 2/, "nothing loaded yet");
  call(0, file("picture.model"));
  call(1, file("picture.words"));
  const near = looked(call, words, new Uint8Array(224 * 224 * 4).fill(200));
  assert.equal(near.length, 12);
  assert.ok(near.every(([w, c, sure], i) => known.get(w) === c && sure > 0 && sure <= 1 && (!i || sure <= near[i - 1][2])));
  assert.throws(() => call(2, new Uint8Array(7)), /operation 2/);
});
