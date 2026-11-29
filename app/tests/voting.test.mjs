// SPDX-License-Identifier: AGPL-3.0-only
// The voting feature (ADR 0035) against what the runtime wrote
// (features/voting/vectors.json, runtime/src/tests.rs a_secret_poll_on_the_test_chain):
// storage addresses, values, the bytes of the calls – and a real ballot made
// by the WebAssembly module that its own verifier accepts.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import * as V from "../features/voting/chain.js";
import { open } from "../features/voting/wasm.js";
import { RULES } from "../features/voting/rules.js";
import { FEATURES } from "../features/list.js";
import { manifest } from "../features/voting/index.js";
import { hex, fromHex } from "../chain/keys.js";

const here = (p) => new URL(p, import.meta.url);
const vectors = JSON.parse(readFileSync(here("../features/voting/vectors.json"), "utf8"));
const strip = (h) => h.replace(/^0x/, "");
const wasm = await open(readFileSync(here("../features/voting/ballot.wasm")));

test("the feature is on the list and declares itself", () => {
  assert.ok(FEATURES.includes("voting"));
  assert.equal(manifest.id, "voting");
  assert.deepEqual(manifest.rules, ["voting"]);
});

test("the rules the app reads are those of rules/alpha.toml", () => {
  const toml = readFileSync(here("../../rules/alpha.toml"), "utf8");
  const value = (name) => toml.match(new RegExp(`\\[voting\\.${name}\\]\\nvalue = "?([^"\\n]*)"?`))[1];
  const secs = (t) => { const [n, u] = t.split(" "); return Number(n) * { minutes: 60, minute: 60, hour: 3600, hours: 3600, days: 86400, day: 86400 }[u]; };
  assert.equal(RULES.sendDelay, secs(value("send_delay")));
  assert.equal(RULES.countWindow, secs(value("count_window")));
  assert.equal(RULES.maxRevotes, Number(value("max_revotes")));
});

test("storage addresses are the runtime's", () => {
  assert.equal(hex(V.at.nextPoll()), strip(vectors.nextPoll.at));
  assert.equal(hex(V.at.poll(0)), strip(vectors.poll.at));
  assert.equal(hex(V.at.leaves(0)), strip(vectors.leaves.at));
  assert.equal(hex(V.at.ballot(0, vectors.ballot.nullifier)), strip(vectors.storedBallot.at));
});

test("stored values decode to what the runtime says they mean", () => {
  const p = V.decodePoll(fromHex(vectors.poll.value));
  assert.equal(p.question, vectors.poll.question);
  assert.deepEqual(p.options, vectors.poll.options);
  for (const k of ["min", "max", "opens", "closes", "censusSize", "censusVersion", "voters"]) assert.equal(p[k], vectors.poll[k], k);
  for (const k of ["root", "scope", "key"]) assert.equal(p[k], vectors.poll[k], k);
  assert.deepEqual(p.result, vectors.poll.result);
  assert.equal(V.decodeStoredBallot(fromHex(vectors.storedBallot.value)).round, vectors.storedBallot.round);
  const leaves = V.decodeLeaves(fromHex(vectors.leaves.value));
  assert.equal(leaves[0].commitment, vectors.commitment);
  assert.deepEqual(V.censusOf(p, [leaves]), [vectors.commitment]);
});

test("the module writes the runtime's calls", () => {
  // the runtime's voter: secret from 64 bytes of 7
  const made = wasm.run("secret", { random: "07".repeat(64) });
  assert.equal(made.commitment, vectors.commitment);
  assert.equal(wasm.run("register", { commitment: made.commitment }).call, strip(vectors.registerCall));
  assert.equal(wasm.run("cast", { poll: 0, ballot: vectors.ballot }).call, strip(vectors.castCall));
  assert.equal(wasm.run("nullifier", { scope: vectors.poll.scope, secret: made.secret }).nullifier, vectors.ballot.nullifier);
});

test("a ballot made on the phone passes the chain's check, and only for its poll", () => {
  const p = V.decodePoll(fromHex(vectors.poll.value));
  const leaves = V.censusOf(p, [V.decodeLeaves(fromHex(vectors.leaves.value))]);
  const { secret } = wasm.run("secret", { random: "07".repeat(64) });
  wasm.loadKey(new Uint8Array(readFileSync(here("../features/voting/keys/census-20.pk"))));
  const context = V.contextOf(p);
  const made = wasm.run("ballot", { poll: 0, context, leaves, secret, chosen: [false, true], round: 2, random: "05".repeat(32) });
  assert.equal(made.ballot.nullifier, vectors.ballot.nullifier, "the same voter, the same tag");
  const key = hex(readFileSync(here("../../crates/capita-ballot/keys/census-20.vk")));
  assert.equal(wasm.run("verify", { context, ballot: made.ballot, key }), true);
  assert.throws(() => wasm.run("verify", { context: { ...context, scope: context.root }, ballot: made.ballot, key }));
  // someone outside the census
  const outsider = wasm.run("secret", { random: "09".repeat(64) }).secret;
  assert.throws(() => wasm.run("ballot", { poll: 0, context, leaves, secret: outsider, chosen: [true, false], round: 1, random: "01".repeat(32) }), /census/);
  // two options where one is allowed
  assert.throws(() => wasm.run("ballot", { poll: 0, context, leaves, secret, chosen: [true, true], round: 1, random: "01".repeat(32) }));
});
