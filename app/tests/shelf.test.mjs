// SPDX-License-Identifier: AGPL-3.0-only
// What the market's screens work out without a browser (task 2.56, ADR
// 0182): the lists agree with the Rust module, a form says the offer it
// shows, who can do what with a sale, which piece of a stranger's file may be
// shown, which address opens, and the demo's market answers what the screens
// ask the real one. The screens themselves: tests/access/market.mjs.
import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync, readdirSync } from "node:fs";
import * as N from "../features/market/names.js";
import * as G from "../features/market/logic.js";
import { LOOK, LOOKUP, PLAY, RULES, SHARE } from "../features/market/rules.js";
import { play, ME } from "../features/market/play.js";
import { examples } from "../features/market/examples.js";
import { market } from "../features/market/market.js";

const read = (p) => readFileSync(new URL(p, import.meta.url), "utf8");
const offerRs = read("../../crates/capita-market/src/offer.rs"), alpha = read("../../rules/alpha.toml");
const folder = "../features/market/";
const code = Object.fromEntries(readdirSync(new URL(folder, import.meta.url)).filter((f) => f.endsWith(".js") && !f.includes("module")).map((f) => [f, read(folder + f)]));
const SCREENS = ["buy.js", "sell.js", "files.js", "quick.js", "bring.js", "index.js"].map((f) => code[f]).join("\n");

test("categories and labels are those of the module, every one with a name and none drawn by mistake", () => {
  const rust = [...offerRs.matchAll(/category\((\d+), "[^"]+", Kind::(\w+)\)/g)].map(([, n, kind]) => [Number(n), kind.toLowerCase()]);
  assert.ok(rust.length > 20);
  assert.deepEqual(Object.entries(N.CATEGORIES).map(([n, [kind]]) => [Number(n), kind]), rust);
  const labels = /LABELS: &\[\(u8, &str\)\] = &\[([\s\S]*?)\];/.exec(offerRs)[1];
  assert.deepEqual(Object.keys(N.LABELS), [...labels.matchAll(/\((\d+),/g)].map((m) => m[1]));
  for (const key of Object.keys(N.DRAWINGS)) assert.ok(["work", "thing", "service"].includes(key) || N.CATEGORIES[key], key);
  for (const kind of ["thing", "work", "service"]) assert.ok(G.categoriesOf(kind).length > 5);
});

test("the days of the words are those of the rules, and playing is off", () => {
  const value = (name) => JSON.parse(new RegExp(`\\n\\[market\\.escrow\\.${name}\\]\\nvalue = (.+)\\n`).exec(alpha)[1]);
  assert.equal(`${G.ESCROW.sendWithinDays} days`, value("send_within"));
  assert.equal(`${G.ESCROW.releaseDays.digital} days`, value("release_digital"));
  assert.equal(`${G.ESCROW.releaseDays.shipping} days`, value("release_shipping"));
  assert.equal(String(PLAY), /\n\[app\.market\.play\]\nvalue = (.+)\n/.exec(read("../../rules/app.toml"))[1]);
  assert.equal(PLAY, false);
  const app = (name) => JSON.parse(new RegExp(`\\n\\[app\\.market\\.${name}\\]\\nvalue = (.+)\\n`).exec(read("../../rules/app.toml"))[1]);
  assert.deepEqual([LOOK, LOOKUP, SHARE], [app("look"), app("lookup"), app("share")]);
  assert.equal(SHARE, false, "nothing is wired to the switch yet");
  assert.equal(LOOKUP, false, "nobody outside is asked before the owner said so");
  assert.equal(RULES.open, false);
});

test("whatever can go wrong has words", () => {
  const raised = new Set(Object.values(code).flatMap((text) => [...text.matchAll(/\bfail\("([a-z-]+)"/g)].map((m) => m[1])));
  // Said as „did not work" or never shown: stopped by hand, faults of the program.
  const plain = ["aborted", "on-sale", "on-the-way", "field", "ticket", "no-room"];
  for (const c of raised) assert.ok(N.WHY[c] || plain.includes(c), `no words for "${c}"`);
  assert.equal(G.why("aborted"), null);
  assert.deepEqual(G.why("field", "price"), [N.FIELDS.price]);
  assert.deepEqual(G.why("no such code"), [N.OTHER]);
  assert.deepEqual(G.why("not-in-country", "DE"), [N.WHY["not-in-country"], { country: "DE" }]);
  // Rule O142: nothing is lost, nothing runs out before one's eyes.
  for (const words of [N.WHY, N.FIELDS, N.STATES, N.STAGES, N.NONE].flatMap(Object.values)) assert.doesNotMatch(words, /\byou lose|you lost|hurry|last chance|only \d+ left/i);
});

test("amounts as people write them", () => {
  for (const [text, n] of [["3", 300], ["12,5", 1250], ["12.50", 1250], [" 0,01 ", 1], ["7.", 700]]) assert.equal(G.parseCents(text), n, text);
  for (const text of ["", "0", "0,00", "-3", "1,234", "1.000,00", "abc", "1e3", "3 €"]) assert.equal(G.parseCents(text), null, text);
  for (const [text, n] of [["", 0], ["0", 0], ["0,00", 0], ["5", 500], ["4,99", 499]]) assert.equal(G.parseCash(text), n, text);
  assert.equal(G.parseCash("five"), null);
  assert.equal(G.cents(1250, ","), "12,50");
});

test("who can do what with a sale, the usual first", () => {
  const sale = (mine, stage, delivery = "shipping") => ({ mine, stage, delivery, bought: 1000 });
  const soon = 2000, late = 1000 + 8 * 86400;
  const is = (what, main, other) => assert.deepEqual(what, { main, other });
  // Nothing was sent: „received" pays at once, so it is never the big button.
  is(G.can(sale("bought", "waiting"), soon), null, "received");
  is(G.can(sale("bought", "waiting", "digital"), soon), null, "received");
  is(G.can(sale("bought", "waiting"), late), "cancel", "received");
  is(G.can(sale("bought", "waiting", "pick-up"), soon), "received", null);
  is(G.can(sale("bought", "sent"), soon), "received", "complain");
  is(G.can(sale("bought", "complained"), soon), null, "received");
  // „Give back" is nowhere the big one, and both are asked for twice.
  is(G.can(sale("sold", "waiting"), soon), "sent", "giveBack");
  is(G.can(sale("sold", "waiting", "pick-up"), soon), null, "giveBack");
  is(G.can(sale("sold", "complained"), soon), null, "giveBack");
  assert.deepEqual(Object.keys(G.SURE).sort(), ["giveBack", "received"]);
  for (const stage of ["accepted", "paid", "refunded"]) for (const mine of ["bought", "sold"]) is(G.can(sale(mine, stage), late), null, null);
});

test("how a checked file is shown says its ending from the check, and nothing else is shown", () => {
  assert.deepEqual(G.shownAs("mp3"), { kind: "sound", mime: "audio/mpeg" });
  assert.deepEqual(["mp4", "svg", "txt", "m4a"].map((e) => G.shownAs(e).kind), ["film", "picture", "text", "sound"]);
  assert.deepEqual(["epub", "pdf"].map((e) => G.shownAs(e).kind), ["book", "pages"]);
  for (const no of ["docx", "html", "", "constructor", "__proto__", undefined]) assert.deepEqual(G.shownAs(no), { kind: "other", mime: "application/octet-stream" });
  // Every ending the check knows has an answer; none of them is a page of the web.
  const gate = read("../../crates/capita-safe/src/gate.rs"), list = gate.slice(gate.indexOf("fn endings"), gate.indexOf("fn endings") + 1600);
  const all = [...list.matchAll(/=> &\["(\w+)"/g)].map((m) => m[1]);
  assert.ok(all.length > 20 && all.includes("epub"));
  for (const e of all) assert.doesNotMatch(G.shownAs(e).mime, /html/);
});

test("a copy gets a name every system takes, and letters are read as they were written", () => {
  assert.equal(G.fileName("Hafen: bei Nacht?/..", "mp3"), "Hafen bei Nacht.mp3");
  assert.equal(G.fileName("../../etc/passwd", "txt"), "etc passwd.txt");
  assert.equal(G.fileName("a\u202egpj.exe", "txt"), "a gpj.exe.txt");
  assert.equal(G.fileName(null, "pdf"), "file.pdf");
  assert.ok(G.fileName("x".repeat(500), "mp3").length < 90);
  assert.equal(G.lettersOf(new Uint8Array([0xef, 0xbb, 0xbf, 0xc3, 0xa4])), "ä");
  assert.equal(G.lettersOf(new Uint8Array([0xe4])), "ä");
  assert.equal(G.lettersOf(new Uint8Array([0xff, 0xfe, 0xe4, 0])), "ä");
  assert.deepEqual([0, 65, 3725, NaN].map(G.clock), ["0:00", "1:05", "1:02:05", "0:00"]);
});

test("an address in a seller's word opens only when it is a plain https one", () => {
  assert.equal(G.linkIn("Here: https://example.org/a?b=1 thanks"), "https://example.org/a?b=1");
  for (const no of ["http://example.org", "javascript:alert(1)", "https://example.org@evil.example/", "https://user:pw@example.org/", "data:text/html,x", "file:///etc/passwd", "example.org", ""]) assert.equal(G.linkIn(no), null, no);
  assert.match(G.linkIn("https://аpple.com/"), /^https:\/\/xn--/, "letters that look alike are shown as they are");
});

const FORM = { kind: "thing", category: 22, title: " Kettle ", text: "Works.", lang: "en", price: 300, photos: [], country: "DE", place: "Freiburg", way: "both", post: [{ to: "DE", cash: 500, currency: "EUR" }], gift: false, declared: true, keep: {} };
test("a form says the offer it shows, there and back", () => {
  const both = G.offerOf(FORM, "ab");
  assert.deepEqual([both.title, both.pickUp, both.place, both.post.length, both.country, both.gift], ["Kettle", true, "Freiburg", 1, "DE", false]);
  const post = G.offerOf({ ...FORM, way: "post" }, "ab");
  assert.deepEqual([post.pickUp, post.place, post.post.length], [false, "", 1], "who only sends does not say where they live");
  const gift = G.offerOf({ ...FORM, gift: true }, "ab");
  assert.deepEqual([gift.gift, gift.pickUp, gift.post], [true, true, []], "given away: picked up");
  const online = G.offerOf({ ...FORM, kind: "service", category: 42 }, "ab");
  assert.deepEqual([online.country, online.place, online.pickUp, online.post], [null, "", false, []]);
  for (const offer of [both, post, gift, online]) {
    const form = G.formOf(offer);
    assert.equal(form.declared, false, "what one declares is said each time");
    assert.deepEqual(G.offerOf({ ...form, declared: true }, offer.id), offer);
  }
  // What the form does not show stays as it was.
  const work = { ...G.offerOf({ ...FORM, kind: "work", category: 1 }, "cd"), work: { id: "ef", bytes: 5 }, label: 3, corner: 2, parts: [], ticket: null };
  assert.deepEqual(G.offerOf({ ...G.formOf(work), declared: true }, "cd"), work);
});

const FAKE = { D: { on: () => false, current: () => ({}), read: async () => null, onForget() {} }, store: { get: () => null, set() {}, del() {} } };
test("the demo's market answers every call the screens make of the real one", () => {
  const real = market({ ...FAKE, module: async () => ({}) }), demo = play({ store: FAKE.store, lang: () => "en" });
  const calls = new Set([...SCREENS.matchAll(/\b(?:e|\(await engine\(\)\))\.(\w+)\(/g)].map((m) => m[1]));
  for (const no of ["preventDefault"]) calls.delete(no);
  assert.ok(calls.size > 25, [...calls].join());
  for (const c of calls) {
    assert.equal(typeof real[c], "function", `market.js has no ${c}`);
    assert.equal(typeof demo[c], "function", `play.js has no ${c}`);
  }
  for (const c of Object.keys(demo.upload)) assert.equal(typeof real.upload[c], "function", `upload.js has no ${c}`);
  assert.equal(real.isPlay, undefined);
});

function demo(open) {
  const kept = new Map(), store = { get: (k) => kept.get(k) ?? null, set: (k, v) => kept.set(k, v), del: (k) => kept.delete(k) };
  return { store, kept, e: play({ store, lang: () => "de", open }) };
}
test("the demo shows examples in the language of the app; nothing can be bought in it while the market is closed", async () => {
  const { e } = demo(false);
  assert.ok((await e.find({})).total >= 8);
  assert.equal((await e.find({ words: "gläser" })).total, 1);
  assert.equal((await e.find({ words: "glaeser hamburg" })).total, 0);
  const { found: [gift] } = await e.find({ gifts: true });
  assert.equal(gift.offer.gift, true);
  await assert.rejects(() => e.cost(gift, "pick-up"), { code: "field" });
  assert.equal((await e.find({ kind: "thing", country: "PT", sort: "cheapest" })).found.every((f) => f.offer.kind === "thing"), true);
  const { found: [first] } = await e.find({ kind: "service" });
  await assert.rejects(() => e.buy(first, { delivery: "digital", cost: first.offer.price }), { code: "closed" });
  await assert.rejects(() => e.publish([G.offerOf(FORM, "ab")]), { code: "closed" });
  await assert.rejects(() => e.upload.run(), { code: "closed" });
  // Every example is one the module would take: a category of its kind, a price, no country without a thing.
  for (const lang of ["en", "de", "fr"]) for (const { offer } of examples(lang, 20000)) {
    assert.equal(N.CATEGORIES[offer.category][0], offer.kind, offer.title);
    assert.ok(offer.price > 0 && offer.title.length <= RULES.titleChars && (offer.kind === "thing") === (offer.country !== null), offer.title);
    if (offer.gift) assert.deepEqual([offer.kind, offer.post, offer.pickUp], ["thing", [], true]);
    if (offer.corner) assert.ok(offer.price <= offer.corner * RULES.corner.step);
  }
});

test("where one may play, a purchase goes its way and nothing leaves the phone", async () => {
  const { e, kept } = demo(true);
  const f = (await e.find({ kind: "thing", max: 1000 })).found.find((x) => !x.offer.gift && x.offer.post.length), cost = await e.cost(f, "shipping");
  assert.equal(cost, f.offer.price + RULES.effortFee);
  const s = await e.buy(f, { delivery: "shipping", cost, address: "Ada" });
  assert.equal((await e.sales())[0].stage, "waiting");
  assert.equal((await e.complain(s.order, "broken")).stage, "complained");
  assert.equal((await e.received(s.order)).stage, "paid");
  await assert.rejects(() => e.received("no such order"), { code: "not-bought" });
  await e.publish([G.offerOf(FORM, "ab")]);
  assert.equal((await e.find({ seller: ME })).total, 1);
  await assert.rejects(() => e.lookOver({ title: "Bitcoin cheap" }), { code: "banned" });
  await e.end(["ab"]);
  assert.equal((await e.own()).length, 0);
  await e.leave();
  assert.equal(kept.size, 0);
});

test("what a stranger wrote goes into the page as text, and the room waits with its engine", () => {
  for (const [f, text] of Object.entries(code)) {
    assert.doesNotMatch(text, /innerHTML|insertAdjacentHTML|outerHTML|document\.write|eval\(/, f);
  }
  assert.doesNotMatch(code["index.js"], /^import .*(market|play|upload|goods)\.js"/m, "the engine is loaded when the room is opened");
});
