// SPDX-License-Identifier: AGPL-3.0-only
// The rooms, the one card, the lock and the doors (task 2.90, ADR 0180),
// without a screen. How they look in Chrome: tests/access/.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync, readdirSync } from "node:fs";
import { RULES } from "../core/rules.js";
import { STAY, PICTURES, firstScreen, roomForRow, roomOf, roomsOf } from "../core/rooms.js";
import { notes } from "../core/notes.js";
import { SAYS, STEPS, missing } from "../core/lock.js";
import { checkDoor } from "../core/doors.js";
import { assemble } from "../core/loader.js";
import { ROOMS } from "../core/words.js";
import { DOORS } from "../doors/list.js";
import { FEATURES } from "../features/list.js";

const read = (p) => readFileSync(new URL(p, import.meta.url), "utf8");
const modules = Object.fromEntries(await Promise.all(FEATURES.map(async (id) => [id, await import(`../features/${id}/index.js`)])));
const { screens } = assemble(FEATURES, modules);
const TOML = read("../../rules/app.toml");
const dial = (name) => JSON.parse(TOML.match(new RegExp(`\\[app\\.${name.replaceAll(".", "\\.")}\\]\\nvalue = (.+)`))[1]);

test("the values are those of rules/app.toml, and every one has a status and a source", () => {
  assert.deepEqual(RULES.rooms, dial("rooms.order"));
  assert.equal(RULES.wideFrom, dial("rooms.wide_from"));
  assert.deepEqual(RULES.startFirst, dial("start_room.first"));
  assert.equal(RULES.startMember, dial("start_room.member"));
  assert.deepEqual(RULES.cardOrder, dial("card.order"));
  assert.equal(RULES.voteWithinDays, dial("card.vote_within"));
  assert.equal(RULES.door, dial("door.standard"));
  assert.equal(RULES.visitorGrey, dial("visitor.grey"));
  assert.equal(RULES.ageWheel, dial("visitor.age_wheel"));
  assert.equal(RULES.joinEmail, dial("join.email"));
  const locks = [...TOML.matchAll(/^\[app\.unlock\.([a-z_]+)\]$/gm)].map((m) => m[1]);
  assert.deepEqual(RULES.unlock, Object.fromEntries(locks.map((k) => [k, dial(`unlock.${k}`)])));
  for (const [, block] of TOML.matchAll(/^\[app\.[^\]]+\]\n((?:[a-z]+ = .*\n)+)/gm)) {
    assert.match(block, /^status = "(decided|default|example)"$/m);
    assert.match(block, /^source = ".+"$/m);
    assert.match(block, /^note = ".+"$/m);
  }
  assert.ok(read("../design/css/app.css").includes(`@media (min-width:${RULES.wideFrom}px)`), "app.css has the same width");
});

test("five rooms, each with a front screen, a name and a picture", () => {
  assert.deepEqual(roomsOf(screens), [
    { id: "money", front: "home" }, { id: "market", front: "market" }, { id: "talk", front: "chats" },
    { id: "vote", front: "polls" }, { id: "you", front: "you" },
  ]);
  for (const id of RULES.rooms) assert.ok(ROOMS[id] && PICTURES[id], id);
  assert.deepEqual(roomsOf(screens, ["talk"]).map((r) => r.id), ["money", "market", "vote", "you"], "a door hides one");
});

test("every screen is in a room, except the first minute; from a front screen the bar leads on, so it has no arrow", () => {
  const without = [...screens].filter(([, s]) => s.room === null).map(([id]) => id).sort();
  assert.deepEqual(without, ["age", "email", "emailcode", "gift", "link", "name", "welcome"]);
  const html = [read("../index.html"), ...FEATURES.map((id) => modules[id].html ?? "")].join("\n");
  for (const [id, s] of screens) {
    const at = html.indexOf(`data-screen="${id}"`), own = html.slice(at, html.indexOf("</section>", at));
    if (s.front) {
      assert.ok(!own.includes('class="back"'), `${id} is a front screen with a way back`);
      assert.ok(own.includes(`data-rows="${s.room}"`), `${id} has no place for the rows of its room`);
    }
  }
});

test("every row leads to a screen; a row of a room that is off stands in You", () => {
  const rooms = roomsOf(screens);
  const rows = FEATURES.flatMap((id) => modules[id].manifest.entries ?? []);
  assert.ok(rows.length > 8);
  for (const e of rows) assert.equal(roomForRow(rooms, e.room), e.room, e.label);
  const noVote = roomsOf(assemble(FEATURES.filter((id) => id !== "voting"), modules).screens);
  assert.equal(roomForRow(noVote, "vote"), "you");
});

test("what comes in front of a room leaves the person in it", () => {
  assert.equal(roomOf(screens, "poll", "money"), "vote");
  assert.equal(roomOf(screens, "news", "talk"), "talk");
  assert.equal(roomOf(screens, "scan", null), RULES.startMember);
  assert.equal(roomOf(screens, "gift", "talk"), null);
  assert.equal(screens.get("news").room, STAY);
});

test("a new person lands where there is something", () => {
  const rooms = roomsOf(screens), land = (door, ...full) => firstScreen(screens, rooms, door, (r) => ["money", "you", ...full].includes(r));
  assert.equal(land(null), "home", "nothing anywhere: Money");
  assert.equal(land(null, "talk"), "chats");
  assert.equal(land(null, "talk", "market"), "market");
  assert.equal(land({ first: "statistics" }, "vote", "talk"), "statistics", "the door knows better");
  assert.equal(land({ first: "statistics" }, "talk"), "chats", "but not into an empty room");
  assert.equal(land({ first: "nowhere" }), "home");
});

function board(at = 1000) {
  const box = new Map(), clock = { now: at };
  const store = { get: (k) => box.get(k) ?? null, set: (k, v) => box.set(k, v), del: (k) => box.delete(k) };
  let painted = 0;
  const make = () => notes({ store, now: () => clock.now, changed: () => { painted++; } });
  return { n: make(), again: make, box, clock, painted: () => painted };
}
const note = (kind, more = {}) => ({ kind, title: kind, text: "", ...more });

test("one card: the most important kind, within it the newest; everything stands in the news, newest first", () => {
  const { n, clock } = board();
  assert.equal(n.card(), null);
  n.set("wallet.step", note("step"));
  clock.now++;
  n.set("shop.order", note("person"));
  clock.now++;
  n.set("kudos.claim", note("arrived"));
  assert.equal(n.card().key, "shop.order");
  clock.now++;
  n.set("kudos.button", note("person"));
  assert.equal(n.card().key, "kudos.button");
  clock.now++;
  n.set("voting.hint", note("vote"));
  n.set("wallet.account", note("safety"));
  assert.equal(n.card().key, "wallet.account");
  assert.deepEqual(n.list().map((x) => x.key).slice(2), ["kudos.button", "kudos.claim", "shop.order", "wallet.step"]);
  n.set("wallet.account", null);
  assert.equal(n.card().key, "kudos.button");
  assert.throws(() => n.set("x.y", note("shout")), /no kind of news/);
});

test("the bell counts what nobody looked at; the same news twice is one, another tag is new", () => {
  const { n, again, clock, painted } = board();
  n.set("shop.order", note("person", { tag: 7 }));
  assert.equal(n.fresh(), 1);
  n.see(["shop.order", "not.there"]);
  assert.equal(n.fresh(), 0);
  const before = painted();
  n.set("shop.order", note("person", { tag: 7 }));
  assert.equal(painted(), before, "nothing changed, nothing painted");
  n.set("shop.order", note("person", { tag: 7, text: "other words" }));
  assert.equal(n.fresh(), 0);
  assert.equal(painted(), before + 1);
  // The app opens again: still seen, still as old as it is.
  clock.now += 500;
  const later = again();
  later.set("shop.order", note("person", { tag: 7 }));
  assert.equal(later.fresh(), 0);
  assert.equal(later.list()[0].at, 1000);
  later.set("shop.order", note("person", { tag: 8 }));
  assert.equal(later.fresh(), 1);
  assert.equal(later.list()[0].at, 1500);
});

test("news end by themselves, and a poll is news only shortly before its end", () => {
  const { n, clock } = board(), day = 86400000;
  n.set("a.until", note("arrived", { until: 2000 }));
  n.set("a.ends", note("vote", { ends: 1000 + (RULES.voteWithinDays + 1) * day }));
  assert.deepEqual(n.list().map((x) => x.key), ["a.until"]);
  assert.equal(n.fresh(), 1, "what does not show yet is not counted");
  clock.now += day;
  assert.deepEqual(n.list().map((x) => x.key), ["a.ends"]);
  clock.now += 3 * day;
  assert.deepEqual(n.list(), []);
});

test("what only the person may see leaves nothing in the storage; gone is gone", () => {
  const { n, box } = board();
  n.set("voting.hint", note("vote", { quiet: true, tag: 3 }));
  n.see(["voting.hint"]);
  assert.equal(box.size, 0);
  assert.equal(n.fresh(), 0);
  n.set("shop.order", note("person"));
  assert.ok(box.has("news"));
  n.set("shop.order", null);
  assert.ok(!box.has("news"));
  n.set("shop.order", note("person"));
  n.clear();
  assert.equal(box.size, 0);
  assert.equal(n.card(), null);
});

test("the lock names the one step that is missing, and nobody is sent to verify for nothing", () => {
  const who = (...done) => ({ reached: (s) => done.includes(s) });
  assert.equal(missing("chat", who()), "email");
  assert.equal(missing("chat", who("email")), null);
  assert.equal(missing("vote", who()), "email", "one step after the other");
  assert.equal(missing("vote", who("email")), "id");
  assert.equal(missing("vote", who("email", "id")), null);
  assert.equal(missing("x", { ...who("email", "id"), table: { x: "later" } }), "later");
  assert.equal(missing("x", { ...who(), table: { x: "visitor" } }), null);
  assert.throws(() => missing("cellar", who()), /no lock "cellar"/);
  for (const step of [...STEPS.slice(1), "account", "later"]) assert.equal(SAYS[step].length, 3, step);
  for (const step of Object.values(RULES.unlock)) assert.ok([...STEPS, "later"].includes(step));
});

test("every lock a screen has stands in rules/app.toml, and every one there is on a screen", () => {
  const html = FEATURES.map((id) => [modules[id].html, ...Object.values(modules[id].parts ?? {})].join("\n")).join("\n");
  const code = FEATURES.map((id) => read(`../features/${id}/index.js`)).join("\n");
  const used = new Set([...html.matchAll(/data-lock="([^"]+)"/g)].map((m) => m[1]));
  for (const id of FEATURES) for (const e of modules[id].manifest.entries ?? []) if (e.lock) used.add(e.lock);
  for (const [, what] of code.matchAll(/ui\.lock\([^)]*"([a-z]+)" : null\)/g)) used.add(what);
  assert.deepEqual([...used].sort(), Object.keys(RULES.unlock).sort());
});

test("the doors: a file each, the standard one open, none leads to a screen that is not there", () => {
  assert.deepEqual(readdirSync(new URL("../doors/", import.meta.url)).filter((f) => f.endsWith(".json")).sort(), DOORS.map((d) => `${d}.json`).sort());
  const doors = DOORS.map((id) => checkDoor(JSON.parse(read(`../doors/${id}.json`)), id));
  for (const d of doors) for (const s of [d.first ?? "home", ...d.tour]) assert.ok(screens.has(s), `door ${d.id}: ${s}`);
  assert.ok(doors.find((d) => d.id === RULES.door).on);
  // Closed until decided: O126 (once the market has goods), O120 and task 6.8.
  assert.deepEqual(doors.filter((d) => !d.on).map((d) => d.id), ["birthday", "revolution"]);
  const one = JSON.parse(read("../doors/oneness.json"));
  assert.throws(() => checkDoor(one, "other"), /not the name/);
  assert.throws(() => checkDoor({ ...one, hidden: ["money"] }, "oneness"), /never Money or You/);
  assert.throws(() => checkDoor({ ...one, extra: 1 }, "oneness"), /other fields/);
  assert.throws(() => checkDoor({ ...one, picture: "skull" }, "oneness"), /no picture/);
});
