// SPDX-License-Identifier: AGPL-3.0-only
// A report of ratings in the chat (task 2.73, ADR 0173): the app's own module
// makes the call the runtime takes (ratings-vectors.json:
// runtime/src/tests/ratings.rs).
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import * as V from "../features/voting/chain.js";
import { open as openWasm } from "../features/voting/wasm.js";
import { hex, fromHex } from "../chain/keys.js";

const here = (p) => new URL(p, import.meta.url);
const strip = (h) => h.replace(/^0x/, "");
const X = JSON.parse(readFileSync(here("../features/voting/ratings-vectors.json"), "utf8"));

test("the round is found and read as the runtime wrote it", () => {
  assert.equal(hex(V.ratingsRoundAt()), strip(X.round.at));
  const round = V.decodeRatingsRound(fromHex(strip(X.round.value)));
  assert.equal(round.month, X.month);
  assert.equal(strip(round.root), strip(X.root));
  assert.deepEqual([round.censusSize, round.voters, round.until], [X.round.censusSize, X.round.voters, X.round.until]);
});

test("the module hands in a report: one tag a month, bound to its numbers", async () => {
  const wasm = await openWasm(readFileSync(here("../features/voting/ballot.wasm")));
  wasm.loadKey(new Uint8Array(readFileSync(here("../features/voting/keys/census-20.pk"))));
  const ask = {
    genesis: strip(X.genesis), month: X.month, report: strip(X.report), secret: X.secret,
    root: X.root, leaves: [X.leaf], random: strip(X.random),
  };
  const made = wasm.run("ratings", ask);
  assert.equal(made.nullifier, X.nullifier);
  // The proof is fresh each time; everything before it is the runtime's own.
  const fixed = (call) => strip(call).slice(0, strip(call).indexOf(X.nullifier) + X.nullifier.length);
  assert.equal(fixed(made.call), fixed(X.call));
  assert.equal(strip(made.call).length, strip(X.call).length);
  assert.notEqual(wasm.run("ratings", { ...ask, month: X.month + 1 }).nullifier, X.nullifier);
  assert.throws(() => wasm.run("ratings", { ...ask, report: ask.report.slice(2) }), /bytes/);
  assert.throws(() => wasm.run("ratings", { ...ask, leaves: ["0".repeat(64)] }), /census/);
});
