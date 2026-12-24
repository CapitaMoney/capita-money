// SPDX-License-Identifier: AGPL-3.0-only
// The course of a video call (features/chat/call.js, ADR 0072) between two
// phones made of plain objects: no browser, no network. A real call between
// two browsers: tests/phones/chat.mjs.
import { test } from "node:test";
import assert from "node:assert/strict";
import { calls } from "../features/chat/call.js";

/**
 * Two phones. What goes from one to the other, and a connection that comes up,
 * takes a turn of the event loop; `quiet()` waits until nothing of it is on
 * its way any more, however busy the computer is. `hold` keeps steps back
 * until `release`.
 */
function pair({ ringSecs = 45, quietSecs = 0, camera, elsewhere } = {}) {
  const open = new Set();
  let busy = 0;
  const later = (what) => { busy++; setImmediate(() => { busy--; what(); }); };
  // Between two turns all promises are dealt with, so nothing new comes after busy is 0.
  const quiet = async () => { do await new Promise((r) => setImmediate(r)); while (busy); };
  function stream() {
    const tracks = ["audio", "video"].map((kind) => ({ kind, enabled: true, stop() { open.delete(this); } }));
    tracks.forEach((t) => open.add(t));
    return { getTracks: () => tracks, getVideoTracks: () => tracks.filter((t) => t.kind === "video") };
  }
  class Peer {
    iceGatheringState = "complete"; connectionState = "new"; static all = [];
    constructor(settings) { this.settings = settings; Peer.all.push(this); }
    addTrack() {}
    addTransceiver() {}
    async setLocalDescription() { this.localDescription = { sdp: this.remoteDescription ? "answer" : "offer" }; this.#both(); }
    async setRemoteDescription(d) { if (d.sdp === "nonsense") throw new Error("sdp"); this.remoteDescription = d; this.#both(); }
    #both() {
      if (!this.localDescription || !this.remoteDescription) return;
      later(() => { this.connectionState = "connected"; this.onconnectionstatechange?.(); });
    }
    close() { this.closed = true; }
  }
  let n = 0, held = null;
  const ids = ["b", "a", "d", "c", "f", "e"];
  const phones = {};
  for (const [me, other] of [["ada", "ben"], ["ben", "ada"]]) {
    const log = [], sent = [];
    phones[me] = Object.assign(calls({
      ringSecs, quietSecs, elsewhere, media: camera ?? (async () => stream()), Peer, stun: async () => ["stun:x"],
      changed: (c, why) => log.push(why ?? c.state),
      send: async (chat, what, ring, text) => {
        const id = ids[n++ % ids.length];
        const step = { call: ring ?? id, chat: me, what, text: text ?? "", at: n, age: 0 };
        sent.push(step);
        const go = () => phones[other].heard(step);
        if (held) held.push(go); else later(go);
        return id;
      },
    }), { log, sent });
  }
  return { ...phones, open, Peer, quiet, hold() { held = []; }, release() { const all = held; held = null; all.forEach((go) => go()); } };
}

test("called, taken, talking, over; the cameras go off", async () => {
  const p = pair();
  await p.ada.start("ben");
  await p.quiet();
  assert.equal(p.ben.current().state, "ringing");
  // Until it is taken the called phone did nothing: no camera, no connection.
  assert.equal(p.open.size, 2);
  assert.equal(p.Peer.all.length, 1);
  assert.deepEqual(p.Peer.all[0].settings, { iceServers: [{ urls: ["stun:x"] }] });
  await p.ben.take();
  await p.quiet();
  assert.deepEqual([p.ada.current().state, p.ben.current().state], ["talking", "talking"]);
  assert.equal(p.ada.toggle("audio"), false);
  assert.equal(p.ada.toggle("audio"), true);
  // Behind another app no camera runs; one switched off stays off after it.
  const camera = p.ada.current().mine.getVideoTracks()[0];
  p.ada.hidden(true);
  assert.equal(camera.enabled, false);
  p.ada.hidden(false);
  assert.equal(camera.enabled, true);
  p.ada.toggle("video");
  p.ada.hidden(true);
  p.ada.hidden(false);
  assert.equal(camera.enabled, false);
  p.ada.end();
  await p.quiet();
  assert.deepEqual([...new Set(p.ada.log)], ["calling", "joining", "talking", "over"]);
  assert.deepEqual([...new Set(p.ben.log)], ["ringing", "joining", "talking", "over"]);
  assert.equal(p.open.size, 0);
  assert.ok(p.Peer.all.every((c) => c.closed));
});

test("not taken, given up, nobody there, too late", async (test) => {
  test.mock.timers.enable({ apis: ["setTimeout"] });
  const p = pair({ ringSecs: 45 });
  await p.ada.start("ben");
  await p.quiet();
  p.ben.end();
  await p.quiet();
  assert.deepEqual([p.ada.log.at(-1), p.ben.log.at(-1)], ["refused", "over"]);
  await p.ada.start("ben");
  await p.quiet();
  p.ada.end();
  await p.quiet();
  assert.equal(p.ben.log.at(-1), "missed");
  await p.ada.start("ben");
  await p.quiet();
  test.mock.timers.tick(45_000);
  await p.quiet();
  assert.deepEqual([p.ada.log.at(-1), p.ben.log.at(-1)], ["no-answer", "missed"]);
  assert.equal(p.open.size, 0);
  p.ben.heard({ call: "x", chat: "ada", what: "ring", text: "offer", age: 46 });
  assert.deepEqual([p.ben.current(), p.ben.log.at(-1)], [null, "missed"]);
});

test("both call each other at once: one call, nobody has to take it", async () => {
  for (const early of [false, true]) {
    const p = pair();
    if (!early) p.hold();
    const both = Promise.all([p.ada.start("ben"), p.ben.start("ada")]);
    for (const x of [p.ada, p.ben]) x.toggle("audio");
    await both;
    if (!early) p.release();
    await p.quiet();
    assert.deepEqual([p.ada.current()?.state, p.ben.current()?.state], ["talking", "talking"]);
    assert.equal(p.ada.current().ring, p.ben.current().ring);
    assert.equal(p.open.size, 4);
    // Who switched the sound off before is still silent in the call it became.
    for (const x of [p.ada, p.ben]) assert.deepEqual(x.current().mine.getTracks().map((t) => t.enabled), [false, true]);
  }
});

test("steps of other calls, other chats and broken ones do nothing", async () => {
  const p = pair();
  await p.ada.start("ben");
  await p.quiet();
  const { ring } = p.ada.current();
  // Somebody else knows the id, or Ben names another call.
  p.ada.heard({ call: ring, chat: "eve", what: "answer", text: "answer", age: 0 });
  p.ada.heard({ call: ring, chat: "eve", what: "end", text: "", age: 0 });
  p.ada.heard({ call: "other", chat: "ben", what: "answer", text: "answer", age: 0 });
  assert.equal(p.ada.current().state, "calling");
  // A second caller hears that it is busy; the call goes on.
  p.ada.heard({ call: "z", chat: "eve", what: "ring", text: "offer", age: 0 });
  assert.equal(p.ada.current().state, "calling");
  assert.deepEqual(p.ada.sent.at(-1), { call: "z", chat: "ada", what: "end", text: "", at: p.ada.sent.at(-1).at, age: 0 });
  // One answer is enough, however often they ring.
  p.ada.heard({ call: "y", chat: "eve", what: "ring", text: "offer", age: 0 });
  assert.equal(p.ada.sent.filter((x) => x.what === "end").length, 1);
  // An answer no browser can read ends the call and says so.
  p.ada.heard({ call: ring, chat: "ben", what: "answer", text: "nonsense", age: 0 });
  await p.quiet();
  assert.equal(p.ada.current(), null);
  assert.equal(p.ben.log.at(-1), "missed");
});

test("no camera: no call, and nothing was sent", async () => {
  const p = pair({ camera: async () => { throw new Error("not allowed"); } });
  await p.ada.start("ben");
  assert.deepEqual(p.ada.log, ["calling", "no-camera"]);
  assert.deepEqual(p.ada.sent, []);
});

test("ended while the camera starts: it goes off again", async () => {
  const p = pair();
  const going = p.ada.start("ben");
  p.ada.end();
  await going;
  assert.equal(p.open.size, 0);
  assert.deepEqual(p.ada.sent, []);
});

test("not now: quiet for a while; and nobody rings without end", async () => {
  const p = pair({ quietSecs: 60 });
  await p.ada.start("ben");
  await p.quiet();
  p.ben.end();
  await p.quiet();
  await p.ada.start("ben");
  await p.quiet();
  assert.deepEqual([p.ben.current(), p.ben.log.at(-1)], [null, "missed"]);
  const ring = (call) => p.ben.heard({ call, chat: "eve", what: "ring", text: "offer", at: 1, age: 0 });
  const end = (call) => p.ben.heard({ call, chat: "eve", what: "end", text: "", at: 2, age: 0 });
  for (const id of ["1", "2", "3"]) { ring(id); assert.equal(p.ben.current().ring, id); end(id); }
  ring("4");
  assert.equal(p.ben.current(), null);
  p.ada.end();
});

test("late steps: an ended call does not ring, an older one does not replace a newer", () => {
  const { ben } = pair({ quietSecs: 60 });
  const step = (call, what, at) => ben.heard({ call, chat: "eve", what, text: "offer", at, age: 0 });
  step("1", "end", 5);
  step("1", "ring", 4);
  assert.equal(ben.current(), null);
  step("3", "ring", 9);
  step("2", "ring", 8);
  assert.equal(ben.current().ring, "3");
  ben.end();
});

test("behind a check nothing rings", () => {
  const { ben } = pair({ elsewhere: () => true });
  ben.heard({ call: "1", chat: "eve", what: "ring", text: "offer", at: 1, age: 0 });
  assert.deepEqual([ben.current(), ben.log], [null, ["missed"]]);
});
