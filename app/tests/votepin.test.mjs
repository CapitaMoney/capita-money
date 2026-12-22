// SPDX-License-Identifier: AGPL-3.0-only
// The two voting PINs (ADR 0054): which one counts shows nowhere, a change
// under force leaves the voting PIN alone, wrong PINs make the app wait.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { SLOTS, newPins, oneMoreWrong, openPin, waitsUntil } from "../features/voting/pin.js";
import { RULES } from "../features/voting/rules.js";

const sizes = (state) => state.slots.map((s) => s.length);

test("the voting PIN counts, the safe one does not, any other opens nothing", async () => {
  const state = await newPins(null, "1111", "2222");
  assert.equal((await openPin(state, "1111")).counts, true);
  assert.equal((await openPin(state, "2222")).counts, false);
  assert.equal(await openPin(state, "3333"), null);
  assert.equal(await newPins(null, "1111", "1111"), "same");
  // what is stored tells nothing: slots of one size, no PIN, no word
  assert.equal(state.slots.length, SLOTS);
  assert.equal(new Set(sizes(state)).size, 1);
  assert.deepEqual(Object.keys(state).sort(), ["salt", "slots"]);
});

test("a change with the voting PIN replaces both", async () => {
  const state = await newPins(null, "1111", "2222");
  const next = await newPins({ state, opened: await openPin(state, "1111") }, "3333", "4444");
  assert.equal((await openPin(next, "3333")).counts, true);
  assert.equal((await openPin(next, "4444")).counts, false);
  for (const old of ["1111", "2222"]) assert.equal(await openPin(next, old), null, old);
});

test("a change under force looks the same, and the voting PIN stays the one it was", async () => {
  const state = await newPins(null, "1111", "2222");
  const forced = await newPins({ state, opened: await openPin(state, "2222") }, "3333", "4444");
  assert.equal((await openPin(forced, "3333")).counts, false, "the 'voting' PIN the other person saw");
  assert.equal((await openPin(forced, "4444")).counts, false);
  assert.equal((await openPin(forced, "1111")).counts, true);
  assert.equal(await openPin(forced, "2222"), null);
  // as many slots stay as they were as in an honest change
  const free = await newPins({ state, opened: await openPin(state, "1111") }, "3333", "4444");
  const kept = (next) => next.slots.filter((s, i) => s === state.slots[i]).length;
  assert.equal(kept(forced), 1);
  assert.equal(kept(free), 1);
  assert.deepEqual(sizes(forced), sizes(free));
  assert.equal(forced.salt, free.salt);
  // again under force, then freely: the voter gets everything back
  const twice = await newPins({ state: forced, opened: await openPin(forced, "3333") }, "5555", "6666");
  assert.equal((await openPin(twice, "1111")).counts, true);
  const back = await newPins({ state: twice, opened: await openPin(twice, "1111") }, "7777", "8888");
  assert.equal((await openPin(back, "7777")).counts, true);
  assert.equal((await openPin(back, "8888")).counts, false);
});

test("a PIN of now is refused as a new one, whichever PIN opened the change", async () => {
  const state = await newPins(null, "1111", "2222");
  for (const by of ["1111", "2222"]) {
    const opened = await openPin(state, by);
    for (const taken of ["1111", "2222"]) {
      assert.equal(await newPins({ state, opened }, taken, "9999"), "used");
      assert.equal(await newPins({ state, opened }, "9999", taken), "used");
    }
  }
});

test("wrong PINs in a row make the app wait, and never lock anybody out", () => {
  let wrong = null;
  for (let i = 1; i < RULES.pinTries; i++) {
    wrong = oneMoreWrong(wrong, 1000, RULES);
    assert.equal(waitsUntil(wrong, 1000), null, `after ${i}`);
  }
  wrong = oneMoreWrong(wrong, 1000, RULES);
  assert.equal(waitsUntil(wrong, 1000), 1000 + RULES.pinWait);
  assert.equal(waitsUntil(wrong, 1000 + RULES.pinWait), null);
  wrong = oneMoreWrong(wrong, 1000 + RULES.pinWait, RULES);
  assert.equal(waitsUntil(wrong, 1000 + RULES.pinWait), null, "all tries again after the wait");
});

test("the screens know the difference only where the ballot is made", () => {
  const code = readFileSync(new URL("../features/voting/index.js", import.meta.url), "utf8");
  assert.equal(code.split(".counts").length, 2, "read once: for `keep`");
  assert.match(code, /keep: !pin\.counts/);
});
