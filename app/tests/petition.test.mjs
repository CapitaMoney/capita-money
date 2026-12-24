// SPDX-License-Identifier: AGPL-3.0-only
// The petition door in the app (rule 22, ADR 0131), against what the
// runtime writes (petition-vectors.json: runtime/src/tests/petition.rs).
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import * as V from "../features/voting/chain.js";
import { RULES } from "../features/voting/rules.js";
import { TOPICS } from "../features/voting/topics.js";
import { stageWords, stepWords, topicHint, findings, signable, bytesOf, topicTitle } from "../features/voting/petition.js";
import { open as openWasm } from "../features/voting/wasm.js";
import { hex, fromHex } from "../chain/keys.js";
import { t } from "../core/words.js";

const here = (p) => new URL(p, import.meta.url);
const strip = (h) => h.replace(/^0x/, "");
const X = JSON.parse(readFileSync(here("../features/voting/petition-vectors.json"), "utf8"));
const toml = readFileSync(here("../../rules/alpha.toml"), "utf8");
const wasm = await openWasm(readFileSync(here("../features/voting/ballot.wasm")));
const day = (secs) => `<${secs}>`;
const read = (v, decode) => decode(fromHex(strip(v.value)));

test("the topics are the rules of the register, and something new", () => {
  const ids = [...toml.matchAll(/\[\[register\]\]\nid = "([^"]+)"/g)].map((m) => m[1]);
  assert.deepEqual(Object.keys(TOPICS).sort(), [...ids, "new"].sort());
  assert.equal(new Set(Object.values(TOPICS)).size, ids.length + 1, "two topics with the same title");
  assert.equal(topicTitle("a-rule-of-tomorrow", t), "a-rule-of-tomorrow");
});

test("the rules the app reads are those of rules/alpha.toml", () => {
  const value = (name) => toml.match(new RegExp(`\\[${name}\\]\\nvalue = "?([^"\\n]*)"?`))[1];
  assert.equal(RULES.petition.companions, parseInt(value("petition.companions"), 10) * 86400);
  assert.equal(RULES.petition.maxTitle, Number(value("petition.max_title")));
  assert.equal(RULES.petition.maxText, Number(value("voting.max_text")));
});

test("storage addresses are the runtime's", () => {
  const at = V.petitionAt;
  for (const [mine, theirs] of [
    [at.nextRoll(), X.nextRoll], [at.roll(0), X.roll], [at.next(), X.nextPetition], [at.petition(0), X.done], [at.words(0), X.words],
    [at.report(0), X.report], [at.proposal(0), X.proposal], [at.removed(0), X.removed], [at.topic(X.topic), X.round], [at.signer(0, X.signer), X.signed],
  ]) assert.equal(hex(mine), strip(theirs.at));
});

test("stored values decode to what the runtime says they mean", () => {
  const roll = read(X.roll, V.decodeRoll);
  for (const [k, v] of Object.entries(X.rollIs)) assert.equal(roll[k], v, k);
  const p = read(X.collecting, V.decodePetition);
  assert.deepEqual([p.topic, p.core, p.roll, p.needed, p.signatures, p.stage.name, p.counts], [X.topic, false, 0, 1, 1, "collecting", null]);
  const done = read(X.done, V.decodePetition);
  assert.equal(done.stage.name, "accepted");
  assert.deepEqual(done.counts, [1, 0]);
  assert.deepEqual(done.steps.map((s) => s.stage.name), ["collecting", "discussion", "research", "report", "writing", "proposal", "vote", "accepted"]);
  assert.deepEqual(done.steps.map((s) => s.at), X.steps);
  assert.equal(done.steps[6].stage.poll, 0);
  assert.deepEqual(read(X.words, V.decodeWords), { title: X.title, text: X.text });
  assert.equal(read(X.report, V.decodeReport).supported, false);
  assert.equal(read(X.report, V.decodeReport).lawful, true);
  assert.equal(read(X.proposal, V.decodeText), "The promo league ends.");
  assert.equal(read(X.removed, V.decodeRemoved).reason, "law");
  const state = read(X.round, V.decodeTopicState);
  assert.deepEqual([state.round.leaders, state.running, state.restsUntil], [[[0, 1]], null, 0]);
  // a value of another form is an error, never half read
  assert.throws(() => V.decodePetition(fromHex(strip(X.done.value) + "00")));
  assert.throws(() => V.decodePetition(fromHex(strip(X.done.value).slice(0, -2))));
});

test("the module opens and signs: same person same tag, other petition other tag, own words", () => {
  const genesis = strip(X.genesis), secret = X.secret;
  const roll = read(X.roll, V.decodeRoll);
  const tag = (kind, number) => wasm.run("tag", { genesis, kind, number, secret }).nullifier;
  assert.equal(tag("open", 0), X.opener);
  assert.equal(tag("sign", 0), X.signer);
  assert.notEqual(tag("sign", 1), X.signer);
  wasm.loadKey(new Uint8Array(readFileSync(here("../features/voting/keys/census-20.pk"))));
  const ask = { genesis, number: 0, secret, root: roll.root, leaves: [X.leaf], random: "05".repeat(32) };
  const signed = wasm.run("petition", { ...ask, kind: "sign" });
  assert.equal(signed.nullifier, X.signer);
  // The proof is fresh each time; everything before it is the runtime's own.
  const fixed = (call, end) => strip(call).slice(0, strip(call).indexOf(end) + end.length);
  assert.equal(fixed(signed.call, X.signer), fixed(X.signCall, X.signer));
  assert.equal(signed.call.length, strip(X.signCall).length);
  const opened = wasm.run("petition", { ...ask, kind: "open", topic: X.topic, title: X.title, text: X.text });
  assert.equal(fixed(opened.call, X.opener), fixed(X.openCall, X.opener));
  assert.equal(opened.call.length, strip(X.openCall).length);
  assert.throws(() => wasm.run("petition", { ...ask, kind: "sign", leaves: ["0".repeat(64)] }), /census/);
  assert.throws(() => wasm.run("petition", { ...ask, kind: "sign", root: X.signer }), /match/);
  assert.throws(() => wasm.run("petition", { ...ask, kind: "vote" }));
});

test("every stage has words, for the screen and for the record", () => {
  const base = { signatures: 3, needed: 20, until: 100, counts: [5, 2] };
  for (const name of V.STAGES) {
    const p = { ...base, stage: { name, poll: 0 } };
    for (const words of [stageWords(p, 50, t, day), stageWords(p, 150, t, day), stepWords(p.stage, t)]) {
      assert.ok(words.length > 4, name);
      assert.ok(!/[{}]|undefined|null/.test(words), words);
    }
  }
  const p = { ...base, stage: { name: "collecting" } };
  assert.match(stageWords(p, 50, t, day), /^3 of 20 .*<100>/);
  assert.match(stageWords(p, 100, t, day), /Not enough/);
  assert.match(stageWords({ ...p, signatures: 20 }, 100, t, day), /with the most/);
  assert.deepEqual([signable(p, 99), signable(p, 100), signable({ ...p, stage: { name: "discussion" } }, 50)], [true, false, false]);
});

test("the form says when a topic is free, and what a report found", () => {
  const free = { round: null, running: null, restsUntil: 0 };
  assert.equal(topicHint(null, 10, t, day), "");
  assert.equal(topicHint(free, 10, t, day), "");
  assert.match(topicHint({ ...free, running: 0 }, 10, t, day), /on its way/);
  assert.match(topicHint({ ...free, restsUntil: 11 }, 10, t, day), /<11>/);
  assert.equal(topicHint({ ...free, restsUntil: 10 }, 10, t, day), "");
  const round = { from: 0, until: 90 * 86400, leaders: [] };
  assert.match(topicHint({ ...free, round }, 10, t, day), /Another petition/);
  assert.match(topicHint({ ...free, round }, RULES.petition.companions, t, day), /can start after/);
  assert.deepEqual([[false, true], [true, true], [true, false]].map(([lawful, supported]) => findings({ lawful, supported }, t)),
    ["Not lawful.", "Lawful. Research supports it.", "Lawful. Research does not support it."]);
  assert.equal(bytesOf("für"), 4);
});
