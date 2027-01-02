// SPDX-License-Identifier: AGPL-3.0-only
// The app as core plus features (ADR 0034 point 5): every feature declares
// itself, the core puts them together as the app does (core/loader.js),
// each one can be switched off by taking it off the list, features reach
// each other only through the core, and what test devices kept before the
// split still loads (core/store.js).
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync, readdirSync, statSync } from "node:fs";
import { FEATURES } from "../features/list.js";
import { CORE_SCREENS, SLOTS, SERVICES, assemble, checkManifest, scope, screensOf } from "../core/loader.js";
import { bus, scopedBus, CORE_EVENTS } from "../core/bus.js";
import { roomsOf } from "../core/rooms.js";
import { scoped, migrate, MOVES } from "../core/store.js";
import * as D from "../core/device.js";

const here = (p) => new URL(p, import.meta.url);
const read = (p) => readFileSync(here(p), "utf8");
const FOLDERS = readdirSync(here("../features/")).filter((f) => statSync(here(`../features/${f}`)).isDirectory()).sort();
const modules = Object.fromEntries(await Promise.all(FOLDERS.map(async (id) => [id, await import(`../features/${id}/index.js`)])));
const INDEX = read("../index.html");

/** The screens the app had before it was split: none may go missing. */
const BEFORE = ["welcome", "name", "gift", "home", "verify", "doc", "check", "verified", "handover", "held", "double", "helper", "scan", "devices",
  "adddevice", "link", "network", "receive", "send", "amount", "sent", "history", "settings", "polls", "poll", "trustee"];
/** Screens of features added since: kudos (task 2.38), vote history (task 2.42), help (task 2.44), funnel notice (task 2.54), voting PINs (task 2.53), a check left at the front desk (task 2.49), statistics (task 2.16), chat (task 2.12), a shop's order (task 2.63), petitions (task 2.88), the rooms Market and You, News, the doors, what is not open yet (task 2.90), from looking around to an account and a year of the past (task 2.14), the market (task 2.56), selling with the camera (task 2.91), the library (task 2.82), cards and people without a document (task 2.9). */
const ADDED = ["library", "viewer", "player", "ticket", "kudos", "votes", "help", "help-page", "funnel", "kudos-reserve", "pins", "queued", "statistics", "chats", "chat", "chatcode", "chatroom", "roomnew", "call", "shop-order", "shop-orders", "petitions", "petition", "petition-new", "market", "you", "news", "door", "locked", "age", "email", "emailcode", "year",
  "search", "offer", "buy", "orders", "order", "complaint", "sell", "upload", "shelf", "sales", "packages", "quick", "bring", "passing", "tour", "report", "reports", "ratings", "way", "card", "card-pay", "card-pin", "vouched", "vouch", "cases", "case", "reported"];
const SCREENS = [...BEFORE, ...ADDED];
/** Where a button may lead besides a screen: where a new person lands, back to what was locked (core/index.js `target`). */
const WAYS = ["look", "first", "join", "onward"];

/** All markup of an assembled app: the core's page and every feature's screens and parts. */
function markup(put) {
  return [INDEX, ...put.features.flatMap((f) => [f.module.html ?? "", ...Object.values(f.module.parts ?? {})])].join("\n");
}
const all = (re, text) => [...text.matchAll(re)].map((m) => m[1]);

test("every feature folder has a manifest the core accepts, and the list names only folders", () => {
  for (const id of FOLDERS) checkManifest(modules[id].manifest, id);
  for (const id of FEATURES) assert.ok(FOLDERS.includes(id), `${id} on the list has no folder`);
  assert.equal(new Set(FEATURES).size, FEATURES.length);
});

test("the whole list makes the app as it was: same screens, no feature left out", () => {
  const put = assemble(FEATURES, modules);
  assert.deepEqual(put.skipped, []);
  assert.deepEqual([...put.screens.keys()].sort(), [...SCREENS].sort());
  assert.equal(put.start, "gift");
  // Without an account: the first minute, and what is public in the rooms (ADR 0181).
  const without = [...put.screens].filter(([, s]) => s.account !== "need").map(([id]) => id).sort();
  assert.deepEqual(without, ["age", "chats", "door", "email", "emailcode", "help", "help-page", "home", "link", "locked", "market", "name", "network", "offer",
    "petition", "petitions", "poll", "polls", "search", "settings", "statistics", "tour", "votes", "welcome", "you"]);
});

test("markup: each screen once, each id once, every slot on the page, every button leads somewhere", () => {
  const put = assemble(FEATURES, modules);
  const text = markup(put);
  const screens = all(/data-screen="([^"]+)"/g, text);
  assert.deepEqual([...screens].sort(), [...SCREENS].sort());
  const ids = all(/\bid="([^"]+)"/g, text);
  assert.deepEqual(ids.filter((id, i) => ids.indexOf(id) !== i), [], "an id used twice");
  assert.deepEqual(all(/data-slot="([^"]+)"/g, INDEX), [...SLOTS]);
  for (const target of all(/data-go="([^"]+)"/g, text)) assert.ok(put.screens.has(target) || WAYS.includes(target), `data-go="${target}"`);
  for (const f of put.features) {
    for (const s of screensOf(f.manifest)) assert.ok((f.module.html ?? "").includes(`data-screen="${s.id}"`));
    assert.equal(all(/data-screen="([^"]+)"/g, f.module.html ?? "").length, screensOf(f.manifest).length, `${f.id}: a screen not in its manifest`);
  }
  for (const s of CORE_SCREENS) assert.ok(INDEX.includes(`data-screen="${s.id}"`));
});

test("turning a feature off = taking it off the list; the rest still make an app", () => {
  const full = assemble(FEATURES, modules);
  for (const off of FEATURES) {
    const list = FEATURES.filter((id) => id !== off);
    const put = assemble(list, modules);
    assert.deepEqual(put.skipped, [], `without ${off}`);
    const gone = screensOf(modules[off].manifest).map((s) => s.id);
    for (const s of gone) assert.ok(!put.screens.has(s), `${s} still there without ${off}`);
    for (const [s, { owner }] of full.screens) if (owner !== off) assert.ok(put.screens.has(s), `${s} lost without ${off}`);
    // A button may still name a screen of the feature that is off: the core
    // then shows home (route). It may not name anything else unknown.
    for (const target of all(/data-go="([^"]+)"/g, markup(put))) {
      assert.ok(put.screens.has(target) || gone.includes(target) || WAYS.includes(target), `without ${off}: data-go="${target}"`);
    }
    // What it put on core screens is gone with it.
    for (const slot of modules[off].manifest.parts ?? []) {
      for (const id of all(/\bid="([^"]+)"/g, modules[off].parts[slot])) assert.ok(!markup(put).includes(`id="${id}"`));
    }
  }
  // Polls off: the bar has one place less; the statistics move to You (rooms.test.mjs).
  const noVoting = assemble(FEATURES.filter((id) => id !== "voting"), modules);
  assert.deepEqual(roomsOf(noVoting.screens).map((r) => r.id), ["money", "market", "talk", "you"]);
  // Only the core: still the first minute, home and settings.
  const bare = assemble([], modules);
  assert.deepEqual([...bare.screens.keys()].sort(), CORE_SCREENS.map((s) => s.id).sort());
  assert.equal(bare.start, null);
});

test("a feature that does not fit is left out, the others load", () => {
  const twin = { ...modules.network, manifest: { ...modules.network.manifest, id: "twin" } };
  const put = assemble(["wallet", "network", "twin", "voting", "ghost", "wallet"], { ...modules, twin });
  assert.deepEqual(put.features.map((f) => f.id), ["wallet", "network", "voting"]);
  assert.deepEqual(put.skipped.map((s) => s.id), ["twin", "ghost", "wallet"]);
  assert.match(put.skipped[0].why, /screen "network" belongs to/);
  assert.match(put.skipped[1].why, /did not load/);
  assert.match(put.skipped[2].why, /listed twice/);
  assert.throws(() => checkManifest({ ...modules.voting.manifest, uses: ["device.read", "wallet.state"] }, "voting"), /no core service "wallet.state"/);
  assert.throws(() => checkManifest({ ...modules.voting.manifest, parts: ["home.middle"] }, "voting"), /no slot/);
  assert.throws(() => checkManifest({ ...modules.wallet.manifest, events: { on: ["core.made.up"], emit: [] } }, "wallet"), /not one the core sends/);
  assert.throws(() => checkManifest({ ...modules.chat.manifest, room: "cellar" }, "chat"), /no room "cellar"/);
  assert.throws(() => checkManifest({ ...modules.chat.manifest, room: undefined }, "chat"), /is the front of no room/);
  assert.throws(() => checkManifest({ ...modules.join.manifest, visit: "email" }, "join"), /not its own screen for people without an account/);
  assert.throws(() => checkManifest({ ...modules.chat.manifest, screens: [{ id: "chats", front: true }] }, "chat"), /not for everybody/);
  assert.throws(() => checkManifest({ ...modules.verify.manifest, steps: { id: "home" } }, "verify"), /not its own screen/);
  const second = { ...modules.market, manifest: { ...modules.market.manifest, id: "stall", screens: [{ id: "stalls", front: true, account: "any" }], entries: [] }, html: '<section data-screen="stalls">' };
  assert.match(assemble(["market", "stall"], { ...modules, stall: second }).skipped[0].why, /the room "market" has its front screen/);
});

test("a feature takes from the core only what its manifest names (uses)", () => {
  for (const id of FOLDERS) {
    const text = read(`../features/${id}/index.js`);
    const uses = modules[id].manifest.uses ?? [];
    for (const list of all(/const \{([^}]+)\} = core;/g, text)) {
      for (const key of list.split(",").map((k) => k.split(":")[0].trim()).filter(Boolean)) {
        assert.ok(uses.some((u) => u === key || u.startsWith(`${key}.`)), `features/${id}: core.${key} is not in its manifest's uses`);
      }
    }
  }
});

test("features reach each other only through the core", () => {
  const ALLOWED = /^(\.\/[\w-]+\.js|\.\.\/\.\.\/(chain|vendor|native)\/[\w./-]+)$/;
  for (const id of FOLDERS) {
    for (const file of readdirSync(here(`../features/${id}/`)).filter((f) => f.endsWith(".js"))) {
      const text = read(`../features/${id}/${file}`);
      for (const spec of all(/(?:import|from)\s*\(?\s*"([^"]+)"/g, text)) {
        assert.match(spec, ALLOWED, `features/${id}/${file} imports ${spec}`);
      }
      assert.ok(!/localStorage|sessionStorage/.test(text), `features/${id}/${file}: storage only through core.store`);
    }
  }
  for (const file of readdirSync(here("../core/"))) {
    for (const spec of all(/(?:import|from)\s*\(?\s*["`]([^"`]+)["`]/g, read(`../core/${file}`))) {
      assert.ok(!spec.startsWith("../features/") || spec === "../features/list.js" || spec === "../features/${id}/index.js", `core/${file} imports ${spec}`);
    }
  }
});

test("a feature gets only the services its manifest names", () => {
  const services = Object.fromEntries(SERVICES.map((s) => [s, () => s]));
  for (const [k, v] of Object.entries(D)) services[`device.${k}`] = v;
  for (const id of FOLDERS) scope(modules[id].manifest, services); // every service it names exists
  const core = scope(modules.voting.manifest, services);
  assert.equal(typeof core.device.read, "function");
  assert.equal(core.device.pay, undefined, "voting does not pay");
  assert.equal(core.account, undefined);
  assert.throws(() => { core.device.pay = D.pay; }, TypeError);
  const verify = scope(modules.verify.manifest, services);
  assert.deepEqual(Object.keys(verify.ui).sort(), ["button", "drawQr", "lock", "para", "plain", "row"], '"ui" gives every ui.*');
  assert.throws(() => scope({ id: "x", uses: ["device.nothing"] }, services), /no core service/);
});

test("the bus: features hear and send only what they declare; nobody listening is no error", async () => {
  const b = bus();
  const wallet = scopedBus(b, "wallet", modules.wallet.manifest.events);
  const verify = scopedBus(b, "verify", modules.verify.manifest.events);
  wallet.on("verify.done", ({ onLedger }) => !onLedger && false);
  assert.deepEqual(await verify.emit("verify.done", { onLedger: false }), [false]);
  assert.throws(() => verify.emit("wallet.anything"), /does not declare/);
  assert.throws(() => wallet.on("devices.link", () => {}), /does not declare/);
  assert.deepEqual(await b.emit("devices.link", {}), [], "devices off: no answer");
  b.on("x.y", () => { throw new Error("no"); });
  let ran = false;
  b.on("x.y", () => { ran = true; });
  await assert.rejects(b.emit("x.y"), /no/);
  assert.ok(ran, "one listener failing does not stop the next");
  // What features say to each other has someone to say it to when all are on.
  const sent = new Set(FEATURES.flatMap((id) => modules[id].manifest.events?.emit ?? []));
  const heard = new Set(FEATURES.flatMap((id) => modules[id].manifest.events?.on ?? []));
  for (const n of sent) assert.ok(heard.has(n), `${n} is sent, nobody hears it`);
  for (const n of heard) assert.ok(sent.has(n) || CORE_EVENTS.includes(n), `${n} is heard, nobody sends it`);
});

test("the rule namespaces a feature follows are in rules/alpha.toml", () => {
  const toml = read("../../rules/alpha.toml");
  const spaces = new Set(all(/^\[([a-z_]+)\./gm, toml));
  for (const id of FOLDERS) for (const r of modules[id].manifest.rules ?? []) assert.ok(spaces.has(r), `${id}: no namespace ${r}`);
});

test("storage: a feature's keys carry its prefix; the old keys move once and nothing is lost", () => {
  const box = new Map();
  const s = { get: (k) => box.get(k) ?? null, set: (k, v) => box.set(k, String(v)), del: (k) => box.delete(k) };
  const wallet = scoped("wallet", s);
  wallet.set("book", "1");
  assert.equal(box.get("wallet.book"), "1");
  assert.throws(() => scoped("Wallet!", s));

  box.clear();
  const demo = JSON.stringify({ v: 1, name: "Anna", balanceCents: 100, history: [] });
  box.set("capita-proto-v1", demo);
  box.set("capita-money-v1", '{"v":1}');
  box.set("capita-proto-offset", "604800000");
  box.set("capita-device-v1", '{"node":"http://n"}');
  box.set("voting.secret", "s");
  assert.equal(migrate(s), 4);
  assert.equal(box.get("wallet.demo"), demo);
  assert.equal(box.get("wallet.book"), '{"v":1}');
  assert.equal(box.get("wallet.offset"), "604800000");
  assert.equal(box.get("core.device"), '{"node":"http://n"}');
  assert.deepEqual(JSON.parse(box.get("core.account")), { v: 1, name: "Anna" });
  assert.equal(box.get("voting.secret"), "s");
  for (const [from] of MOVES) assert.equal(box.has(from), false, `${from} still there`);
  // Once is enough; a later write under an old name is not taken again.
  box.set("capita-proto-v1", "{}");
  assert.equal(migrate(s), 0);
  assert.equal(box.get("wallet.demo"), demo);

  // A fresh device: nothing to move, no account made up.
  box.clear();
  assert.equal(migrate(s), 0);
  assert.equal(box.has("core.account"), false);
  // A new key already there wins over the old one.
  box.clear();
  box.set("capita-money-v1", "old");
  box.set("wallet.book", "new");
  migrate(s);
  assert.equal(box.get("wallet.book"), "new");
  // Every key a feature keeps is its own: the core's device key too.
  assert.ok(read("../core/device.js").includes('const SAVED = "core.device"'));
});

test("what ships: the offline shell caches every module of the core and the features", () => {
  const sw = read("../sw.js");
  const cached = new Set(all(/"([^"]+)"/g, sw.slice(sw.indexOf("const FILES"), sw.indexOf("];"))));
  const want = [
    ...readdirSync(here("../core/")).map((f) => `core/${f}`),
    "features/list.js",
    // the look: the layout and the shared design files, textures too
    "design/css/app.css", "design/css/tokens.css", "design/css/schriften.css", "design/js/designwahl.js",
    ...readdirSync(here("../design/css/kontor/")).map((f) => `design/css/kontor/${f}`),
    ...FEATURES.flatMap((id) => readdirSync(here(`../features/${id}/`)).filter((f) => /\.(js|css)$/.test(f)).map((f) => `features/${id}/${f}`)),
  ];
  for (const f of want) assert.ok(cached.has(f), `sw.js does not cache ${f}`);
  for (const f of cached) if (f !== "./") assert.ok(statSync(here(`../${f}`)).isFile(), `sw.js caches ${f}, which is no file`);
  const build = read("../scripts/build-www.mjs");
  for (const dir of ["core", "features", "chain", "native", "vendor", "design", "content", "doors"]) assert.ok(build.includes(`"${dir}"`), `build-www ships ${dir}`);
});
