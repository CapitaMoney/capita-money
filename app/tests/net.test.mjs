// SPDX-License-Identifier: AGPL-3.0-only
// The door to the native network part (app/native/net.js, ADR 0150) with a
// made-up plugin and a made-up module: what is missing, broken or hostile
// leaves the app with its relays. The two real ends are tested together in
// crates/capita-phone-net, in the phone app by tests/phones/android.mjs.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";

let count = 0;
/** A fresh copy of the module with this plugin. */
async function fresh(plugin) {
  globalThis.Capacitor = plugin && { Plugins: { CapitaNet: plugin } };
  return import(`../native/net.js?${count++}`);
}

/** The module's line: writes down what it is told. */
class NativeLine {
  static all = [];
  constructor(send) { Object.assign(this, { send, got: [], told: [], broken: false }); NativeLine.all.push(this); }
  heard(b) { this.got.push([...b]); }
  giveUp() { this.broken = true; }
  isBroken() { return this.broken; }
  state() { return '{"wifi":true,"power":false,"passing":false}'; }
  passOn(...a) { this.told.push(a); }
}
const wasm = async () => ({ NativeLine });

function plugin(over = {}) {
  const p = {
    sent: [], stopped: [], heard: null, removed: 0, lines: 0,
    status: async () => ({ there: true }),
    addListener: async (name, f) => { assert.equal(name, "data"); p.heard = f; return { remove: () => { p.removed++; } }; },
    start: async () => ({ line: ++p.lines }),
    send: async (m) => { p.sent.push(m); },
    stop: async (m) => { p.stopped.push(m.line); },
    ...over,
  };
  return p;
}
const data = (...bytes) => btoa(String.fromCharCode(...bytes));

test("a browser, a build without the native part and one that fails have no line", async () => {
  for (const p of [
    undefined,
    plugin({ status: async () => ({ there: false }) }),
    plugin({ status: async () => { throw new Error("no library"); } }),
    plugin({ start: async () => { throw new Error("no threads"); } }),
  ]) {
    const N = await fresh(p);
    assert.equal(await N.line(wasm), null);
    assert.deepEqual(N.state(), { wifi: false, power: false, passing: false });
    assert.equal(await N.load("aa", 1, []), false);
  }
});

test("batches go both ways, in order, and only those of this line", async () => {
  const p = plugin({ start: async () => { p.heard({ line: 7, data: data(1) }); p.heard({ line: 6, data: data(9) }); return { line: 7 }; } });
  const N = await fresh(p);
  const [l, again] = await Promise.all([N.line(wasm), N.line(wasm)]);
  assert.equal(l, again);
  p.heard({ line: 7, data: data(2, 255) });
  p.heard({ line: 5, data: null });
  assert.deepEqual(l.got, [[1], [2, 255]]);
  const big = Uint8Array.from({ length: 100_000 }, (_, i) => i % 256);
  await l.send(big);
  assert.equal(p.sent[0].line, 7);
  assert.deepEqual(Uint8Array.from(atob(p.sent[0].data), (c) => c.charCodeAt(0)), big);
  assert.equal(N.state().wifi, true);
});

test("the end of the native part, and what is no bytes, ends the line; relays do for a while", async () => {
  for (const event of [{ data: null }, {}, { data: "%%%" }, { data: 5 }]) {
    const p = plugin();
    const N = await fresh(p);
    const l = await N.line(wasm);
    p.heard({ line: 1, ...event });
    assert.ok(l.isBroken());
    assert.equal(await N.line(wasm), null);
    assert.deepEqual([p.removed, p.stopped], [1, [1]]);
  }
});

test("a shell that never answers holds nobody up, and one that starts too late is stopped", async () => {
  const never = () => new Promise(() => {});
  let begin;
  const slow = plugin({ start: () => new Promise((ok) => { begin = () => ok({ line: 3 }); }) });
  let N = await fresh(slow);
  assert.equal(await N.line(wasm), null);
  begin();
  await new Promise((ok) => setTimeout(ok, 10));
  assert.deepEqual(slow.stopped, [3]);
  N = await fresh(plugin({ status: never }));
  assert.equal(await N.line(wasm), null);
  // not for good: after a rest it is asked again
  const late = plugin({ status: () => (late.asked = (late.asked ?? 0) + 1) > 1 ? { there: true } : Promise.reject(new Error("busy")) });
  N = await fresh(late);
  assert.equal(await N.hasNative(), false);
  assert.equal(await N.hasNative(), false);
  assert.equal(late.asked, 1);
  const now = Date.now;
  Date.now = () => now() + 11 * 60_000;
  try { assert.equal(await N.hasNative(), true); } finally { Date.now = now; }
});

test("a module that takes no line leaves none open", async () => {
  const p = plugin();
  const N = await fresh(p);
  assert.equal(await N.line(async () => ({ NativeLine: class { constructor() { throw new Error("no"); } } })), null);
  assert.deepEqual([p.removed, p.stopped], [1, [1]]);
});

test("passing files on is off until somebody wants it", async () => {
  NativeLine.all = [];
  const p = plugin();
  const N = await fresh(p);
  const l = await N.line(wasm);
  assert.deepEqual(l.told, []);
  await N.passOn(false);
  assert.deepEqual(l.told, [[false, "[]"]]);
  await N.passOn(true, [{ key: "aa", relays: [] }]);
  assert.deepEqual(l.told.at(-1), [true, '[{"key":"aa","relays":[]}]']);
});

test("nothing that crosses the bridge is written to the phone's log", () => {
  const config = JSON.parse(readFileSync(new URL("../capacitor.config.json", import.meta.url), "utf8"));
  assert.equal(config.loggingBehavior, "none");
});
