// SPDX-License-Identifier: AGPL-3.0-only
// The look into the camera that opens a vote, and the hint that a vote can
// be changed unseen (ADR 0053): tries, leaving the screen, what is kept on
// the phone, and when the hint comes.
import { test } from "node:test";
import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { readFile } from "node:fs/promises";
import { Left, WHY, lookIntoCamera } from "../native/unlock.js";
import { t } from "../core/words.js";
import { gate } from "../features/voting/gate.js";
import { openFace } from "../native/ondevice.js";
import * as H from "../features/voting/hint.js";
import { RULES } from "../features/voting/rules.js";

const kept = { print: "UFJJTlQ=", models: [] };

/** A module that answers `answers` in turn. */
function fake(answers) {
  const seen = { steps: [], closed: false };
  return {
    seen,
    check: () => ({
      prepare: async () => {},
      steps: async (random) => { seen.steps.push(random); return { steps: ["left", "blink", "up"] }; },
      unlock: async (steps, rules, print, frames) => { seen.last = { steps, rules, print, frames }; return answers.shift(); },
      close: () => { seen.closed = true; },
    }),
  };
}
const look = (f, more = {}) => lookIntoCamera({
  kept, rules: RULES.look, service: "http://127.0.0.1", video: null, say: () => {}, camera: async () => {}, check: f.check,
  film: async () => ["picture"], pause: async () => {}, ...more,
});

test("a voter has the tries of the rules, each with new steps", async () => {
  const f = fake([{ passed: false, why: "blink" }, { passed: false, why: "other" }, { passed: true }]);
  const said = [];
  assert.equal(await look(f, { say: (x) => said.push(x) }), true);
  assert.equal(f.seen.steps.length, 3);
  assert.equal(new Set(f.seen.steps).size, 3, "the same steps would let a film pass");
  assert.equal(f.seen.last.print, kept.print);
  assert.deepEqual(f.seen.last.rules, { samePerson: 0.363, moves: 2, blink: true, blinkShare: 0.6, depthMin: 0.04, frames: [4, 60] }, "the module takes these and no others");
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
  await assert.rejects(stopped, Left);
  assert.equal(f.seen.closed, true);
});

test("the gate: who may vote, and what to do if not", async () => {
  const at = (o) => gate({ t, needed: true, onPhone: true, checked: false, kept, look: async () => { throw new Error("no look expected"); }, ...o });
  assert.deepEqual(await at({ needed: false }), { open: true });
  assert.deepEqual(await at({ checked: true, kept: null }), { open: true }, "a passed check opens, with a print or without");
  assert.deepEqual(await at({ look: async () => true }), { open: true });
  // never a final no: the passport is always offered on a phone
  const asked = [
    at({ kept: null }), at({ look: async () => false }),
    at({ look: async () => { throw new Error("not one of the pinned models"); } }),
    at({ look: async () => { throw new DOMException("camera", "AbortError"); } }),
    at({ look: async () => { throw new DOMException("camera", "NotAllowedError"); } }),
  ];
  for (const a of await Promise.all(asked)) assert.ok(!a.open && a.passport && a.why.length > 20);
  const browser = await at({ onPhone: false });
  assert.ok(!browser.open && !browser.passport && browser.why);
  await assert.rejects(at({ look: async () => { throw new Left(); } }), Left);
});

/** core/device.js on a phone with `store`. */
async function device(store) {
  globalThis.localStorage = { getItem: (k) => store.get(k) ?? null, setItem: (k, v) => store.set(k, v), removeItem: (k) => store.delete(k) };
  const D = await import("../core/device.js");
  D.load();
  return D;
}

test("a print is kept for its own account only, and a check opens one vote while the app runs", async (ctx) => {
  const store = new Map();
  store.set("core.device", JSON.stringify({ account: "aa", node: "x", service: "y" }));
  const D = await device(store);
  ctx.after(() => { delete globalThis.localStorage; });
  assert.equal(D.face(), null);
  assert.equal(D.keepFace, undefined, "only an accepted verification keeps a print");
  store.set("core.face", JSON.stringify({ account: "aa", print: "UFJJTlQ=", models: [] }));
  assert.equal(D.face().print, "UFJJTlQ=");
  assert.equal(D.checkedWithin(1e9), false, "nothing stored counts as a check just now");
  store.set("core.device", JSON.stringify({ account: "bb", node: "x", service: "y" }));
  D.load();
  assert.equal(D.face(), null, "another account's print opens nothing");
  await D.forget();
  assert.equal(store.get("core.face"), undefined);
});

test("present keeps the print when the chain took the claim, and not for a move", () => {
  const code = readFileSync(new URL("../core/device.js", import.meta.url), "utf8");
  const body = code.slice(code.indexOf("export async function present("), code.indexOf("// ---------------------------------------------------------------- money"));
  const [accepted, keeps] = [body.indexOf("did not accept the verification"), body.indexOf("keepFace(face, late)")];
  assert.ok(accepted > 0 && keeps > accepted, "after the chain was asked");
  assert.ok(body.indexOf('answer.call === "credential.present"') < accepted);
  assert.equal(code.split("keepFace(").length, 3, "defined once, called once");
  assert.match(code, /checked = late \? null :/, "a check judged later (ADR 0056) opens no vote by itself");
});

test("a face print is handed over sealed: the service in between cannot read it", async (ctx) => {
  const store = new Map([["core.device", JSON.stringify({ account: "aa", node: "x", service: "http://127.0.0.1:1/" })]]);
  const D = await device(store);
  ctx.after(() => { delete globalThis.localStorage; });
  let relay = null;
  globalThis.fetch = async (url, init) => {
    const body = JSON.parse(init.body);
    if (String(url).endsWith("put")) relay = body;
    return { ok: true, json: async () => (String(url).endsWith("take") ? { data: relay?.data ?? null } : {}) };
  };
  const [box, key] = [D.newBox(), D.newBox()];
  const code = D.readCode(D.verifyCode(box, "Ewa", key).replace("a=aa", `a=${"ab".repeat(32)}`));
  assert.equal(code.key, key);
  await D.putFace(box, code.key, kept);
  assert.equal(relay.slot, "face");
  assert.ok(!relay.data.includes(kept.print) && !relay.data.includes(key));
  assert.deepEqual(await D.takeFace(box, key), kept);
  assert.equal(await D.takeFace(box, D.newBox()), null, "another key");
  relay = null;
  assert.equal(await D.takeFace(box, key), null, "a helper with an older app hands nothing over");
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
  assert.deepEqual(H.listOf(H.textOf(list, "0x1"), "0x1"), list);
  for (const text of [H.textOf(list, "0x2"), null, "nonsense"]) assert.deepEqual(H.listOf(text, "0x1"), {}, "not another network's");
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
