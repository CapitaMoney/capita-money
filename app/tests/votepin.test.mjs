// SPDX-License-Identifier: AGPL-3.0-only
// The two voting PINs (ADR 0054): which one counts shows nowhere, a change
// under force looks like any other afterwards too, wrong PINs make the app wait.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { newPins, oneMoreWrong, openPin, waitsUntil } from "../features/voting/pin.js";
import { RULES } from "../features/voting/rules.js";

/** What somebody with the phone can find out: which of these PINs open. */
const seen = async (state, ...pins) => Promise.all(pins.map(async (p) => !!(await openPin(state, p))));

test("the voting PIN counts, the safe one does not, any other opens nothing", async () => {
  const state = await newPins(null, "1111", "2222");
  assert.deepEqual(await openPin(state, "1111"), { counts: true });
  assert.deepEqual(await openPin(state, "2222"), { counts: false });
  assert.equal(await openPin(state, "3333"), null);
  await assert.rejects(newPins(null, "1111", "1111"));
  // what is stored tells nothing: two slots of one size, no word
  assert.deepEqual(Object.keys(state).sort(), ["salt", "slots"]);
  assert.equal(state.slots.length, 2);
  assert.equal(state.slots[0].length, state.slots[1].length);
});

test("the slots stand in random order", async () => {
  const first = new Set();
  for (let i = 0; i < 24 && first.size < 2; i++) {
    const { salt, slots } = await newPins(null, "1111", "2222");
    first.add(!!(await openPin({ salt, slots: slots.slice(0, 1) }, "1111")));
  }
  assert.equal(first.size, 2);
});

test("a change under force cannot be told from a free one, not even with the old PINs", async () => {
  const state = await newPins(null, "1111", "2222");
  const free = await newPins(await openPin(state, "1111"), "3333", "4444");
  const forced = await newPins(await openPin(state, "2222"), "3333", "4444");
  const tried = ["1111", "2222", "3333", "4444", "5555"];
  assert.deepEqual(await seen(free, ...tried), [false, false, true, true, false]);
  assert.deepEqual(await seen(forced, ...tried), await seen(free, ...tried));
  assert.deepEqual(forced.slots.map((s) => s.length), free.slots.map((s) => s.length));
  // the difference: under force neither counts
  assert.equal((await openPin(free, "3333")).counts, true);
  for (const p of ["3333", "4444"]) assert.equal((await openPin(forced, p)).counts, false);
  // … whatever is changed after it, until a passport check opens the choice
  const again = await newPins(await openPin(forced, "3333"), "5555", "6666");
  assert.equal((await openPin(again, "5555")).counts, false);
  assert.equal((await openPin(await newPins(null, "7777", "8888"), "7777")).counts, true);
});

test("wrong PINs make the app wait, a right one in between does not help", () => {
  let wrong = null;
  for (let i = 1; i < RULES.pinTries; i++) {
    wrong = oneMoreWrong(wrong, 1000 + i, RULES);
    assert.equal(waitsUntil(wrong, 1000 + i, RULES), null, `after ${i}`);
  }
  wrong = oneMoreWrong(wrong, 1100, RULES);
  const until = 1001 + RULES.pinWait;
  assert.equal(waitsUntil(wrong, 1100, RULES), until, "until the first of them is over");
  assert.equal(waitsUntil(wrong, until - 1, RULES), until);
  assert.equal(waitsUntil(wrong, until, RULES), null);
  // never more than that many in any stretch of the waiting time
  wrong = oneMoreWrong(wrong, until, RULES);
  assert.ok(waitsUntil(wrong, until, RULES) > until);
  // a clock that was ahead locks nobody out
  assert.equal(waitsUntil(Array(9).fill(9e9), 1000, RULES), null);
});

const code = readFileSync(new URL("../features/voting/index.js", import.meta.url), "utf8");
test("the screens: whether a PIN counts is read once, for the ballot; a right PIN clears no wrong ones", () => {
  assert.equal(code.split(".counts").length, 2);
  assert.match(code, /keep: !pin\.counts/);
  const tryPin = code.slice(code.indexOf("async function tryPin"), code.indexOf("/** Asks for a PIN"));
  assert.doesNotMatch(tryPin, /store\.del|"null"/);
});

test("who leaves the network leaves the voting secret and the PINs behind", () => {
  assert.match(code, /core\.network\.left[\s\S]{0,120}"secret", "pins", "wrong", "hints"/);
  // both features that leave do it through the core, which tells the others first
  const core = readFileSync(new URL("../core/index.js", import.meta.url), "utf8");
  assert.match(core, /"device\.forget"\] = async \(\) => \{ await events\.emit\("core\.network\.left"\)/);
});
