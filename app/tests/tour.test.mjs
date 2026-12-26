// SPDX-License-Identifier: AGPL-3.0-only
// The guided tour (task 2.16, ADR 0184), without a screen: the stops as data,
// one a day, off for good with one tap, and what rules/app.toml says.
import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync, readdirSync } from "node:fs";
import { STOPS } from "../features/tour/stops.js";
import { offer, ordered, seen } from "../features/tour/tour.js";
import { RULES } from "../features/tour/rules.js";
import { assemble } from "../core/loader.js";
import { FEATURES } from "../features/list.js";

const read = (p) => readFileSync(new URL(p, import.meta.url), "utf8");
const modules = Object.fromEntries(await Promise.all(FEATURES.map(async (id) => [id, await import(`../features/${id}/index.js`)])));
const { screens } = assemble(FEATURES, modules);
const FRESH = { seen: [], day: null, offered: null, done: false, off: false };
const all = () => true;

test("the value is that of rules/app.toml", () => {
  assert.equal(RULES.on, JSON.parse(read("../../rules/app.toml").match(/\[app\.tour\.on\]\nvalue = (.+)/)[1]));
});

test("about a dozen stops, each a screen that is there, with one sentence", () => {
  assert.ok(STOPS.length >= 10 && STOPS.length <= 14, `${STOPS.length} stops`);
  assert.equal(new Set(STOPS.map((s) => s.screen)).size, STOPS.length);
  for (const s of STOPS) {
    assert.ok(screens.has(s.screen), s.screen);
    assert.ok(s.sentence.length <= 90, s.sentence);
    // A stop says so itself when its screen needs an account.
    if (screens.get(s.screen).account === "need") assert.ok(s.account, `${s.screen} needs an account`);
  }
});

test("the standard door begins with an offer, a room and a poll (concept §6)", () => {
  const door = JSON.parse(read("../doors/oneness.json"));
  assert.deepEqual(ordered(STOPS, door.tour).slice(0, 3).map((s) => s.screen), door.tour.slice(0, 3));
  for (const f of readdirSync(new URL("../doors/", import.meta.url)).filter((f) => f.endsWith(".json"))) {
    const { tour } = JSON.parse(read(`../doors/${f}`));
    assert.equal(ordered(STOPS, tour).length, STOPS.length, f);
  }
});

test("one stop a day: the same one until it is seen or put off, the next tomorrow", () => {
  let { stop, state } = offer(STOPS, FRESH, "2027-01-01", all);
  assert.equal(stop, STOPS[0]);
  assert.equal(offer(STOPS, state, "2027-01-01", all).stop, STOPS[0]);
  state = seen(state, STOPS[0].screen);
  assert.equal(offer(STOPS, state, "2027-01-01", all).stop, null, "seen: nothing more today");
  ({ stop, state } = offer(STOPS, state, "2027-01-02", all));
  assert.equal(stop, STOPS[1]);
  assert.equal(offer(STOPS, { ...state, done: true }, "2027-01-02", all).stop, null, "put off");
});

test("what was visited by itself is not offered; off stays off", () => {
  const state = seen(FRESH, STOPS[0].screen);
  assert.equal(offer(STOPS, state, "2027-01-01", all).stop, STOPS[1]);
  assert.equal(seen(state, STOPS[0].screen), state, "nothing is counted");
  assert.equal(offer(STOPS, { ...FRESH, off: true }, "2027-01-01", all).stop, null);
});

test("without an account only what needs none; with nothing left, nothing", () => {
  const visitor = (s) => !s.account;
  let state = FRESH;
  for (let d = 10; d < 30; d++) {
    const r = offer(STOPS, state, `2027-01-${d}`, visitor);
    if (!r.stop) { state = r.state; break; }
    assert.ok(!r.stop.account);
    state = seen(r.state, r.stop.screen);
  }
  assert.equal(offer(STOPS, state, "2027-02-01", visitor).stop, null);
  assert.ok(offer(STOPS, state, "2027-02-01", all).stop.account);
});
