// SPDX-License-Identifier: AGPL-3.0-only
// The look into the camera that opens a vote, and the hint that a vote can
// be changed unseen (ADR 0053): tries, leaving the screen, what is kept on
// the phone, and when the hint comes.
import { test } from "node:test";
import assert from "node:assert/strict";
import { existsSync } from "node:fs";
import { readFile } from "node:fs/promises";
import { WHY, lookIntoCamera } from "../native/unlock.js";
import { openFace } from "../native/ondevice.js";
import * as H from "../features/voting/hint.js";
import { RULES } from "../features/voting/rules.js";

const kept = { at: 1, print: "UFJJTlQ=", rules: { tries: 3, models: [] } };

/** A module that answers `answers` in turn. */
function fake(answers) {
  const seen = { steps: [], closed: false };
  return {
    seen,
    check: () => ({
      prepare: async () => {},
      steps: async (random) => { seen.steps.push(random); return { steps: ["left", "blink", "up"] }; },
      unlock: async (steps, rules, print, frames) => { seen.last = { steps, print, frames }; return answers.shift(); },
      close: () => { seen.closed = true; },
    }),
  };
}
const look = (f, more = {}) => lookIntoCamera({
  kept, service: "http://127.0.0.1", video: null, say: () => {}, camera: async () => {}, check: f.check,
  film: async () => ["picture"], pause: async () => {}, ...more,
});

test("a voter has the tries of the rules, each with new steps", async () => {
  const f = fake([{ passed: false, why: "blink" }, { passed: false, why: "other" }, { passed: true }]);
  const said = [];
  assert.equal(await look(f, { say: (x) => said.push(x) }), true);
  assert.equal(f.seen.steps.length, 3);
  assert.equal(new Set(f.seen.steps).size, 3, "the same steps would let a film pass");
  assert.equal(f.seen.last.print, kept.print);
  assert.ok(said.some((x) => x.startsWith(WHY.blink)));
  assert.equal(f.seen.closed, true);
});

test("after the last try the look says no and leaves the rest to the passport", async () => {
  const f = fake([1, 2, 3, 4].map(() => ({ passed: false, why: "other" })));
  assert.equal(await look(f), false);
  assert.equal(f.seen.steps.length, 3);
});

test("leaving the screen ends the look; a passed answer that comes later opens nothing", async () => {
  const ctl = new AbortController();
  const f = fake([{ passed: true }]);
  const stopped = look(f, { signal: ctl.signal, film: async () => { ctl.abort(); return ["picture"]; } });
  await assert.rejects(stopped, { name: "AbortError" });
  assert.equal(f.seen.closed, true);
});

test("the phone keeps the print of its own account and forgets it with the network", async () => {
  const store = new Map();
  globalThis.localStorage = { getItem: (k) => store.get(k) ?? null, setItem: (k, v) => store.set(k, v), removeItem: (k) => store.delete(k) };
  const D = await import("../core/device.js");
  store.set("core.device", JSON.stringify({ account: "aa", node: "x", service: "y" }));
  D.load();
  assert.equal(D.face(), null);
  D.keepFace({ print: undefined, rules: {} });
  assert.equal(D.face(), null);
  D.keepFace({ print: "UFJJTlQ=", rules: { tries: 3, samePerson: 0.363, spotCheck: "none" } });
  assert.equal(D.face().print, "UFJJTlQ=");
  assert.equal(D.face().rules.tries, 3);
  store.set("core.device", JSON.stringify({ account: "bb", node: "x", service: "y" }));
  D.load();
  assert.equal(D.face(), null, "another account's print opens nothing");
  await D.forget();
  assert.equal(store.get("core.face"), undefined);
  delete globalThis.localStorage;
});

test("the hint comes once, at a later start, while the poll is open", () => {
  const share = RULES.revoteHintWithin;
  const list = H.planned({}, 7, 1000, 2000, share, 0.5);
  assert.deepEqual(list, { 7: { made: 1000, at: 1250, closes: 2000 } });
  assert.equal(H.due(list, 1300, 900), null, "not in the start the vote was cast in");
  assert.equal(H.due(list, 1200, 1100), null, "not before its moment");
  assert.equal(H.due(list, 1300, 1100), 7);
  assert.equal(H.due(list, 2000, 1100), null, "not after the poll closed");
  assert.deepEqual(H.without(list, 7, 1300), {});
  assert.deepEqual(H.without(list, 8, 1300), list);
  assert.deepEqual(H.without(list, 8, 2000), {}, "closed polls go too");
  assert.deepEqual(H.planned({}, 7, 1000, 2000, 0, 0.5), {}, "0 % switches it off");
});

const built = new URL("../features/verify/face.wasm", import.meta.url);
test("the module makes the steps and refuses to unlock without its models", { skip: !existsSync(built) && "face.wasm not built here" }, async () => {
  const face = await openFace(await readFile(built));
  const rules = { samePerson: 0.363, moves: 2, blink: true, blinkShare: 0.6, depthMin: 0.04, frames: [4, 60] };
  const { steps } = face.steps({ random: Buffer.alloc(16, 5).toString("base64"), rules });
  assert.equal(steps.length, 3);
  assert.ok(steps.includes("blink"));
  assert.throws(() => face.unlock({ steps: "left", rules, print: Buffer.alloc(512).toString("base64"), frames: [] }), /print/);
});
