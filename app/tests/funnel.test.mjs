// SPDX-License-Identifier: AGPL-3.0-only
// The funnel notice (task 2.54, ADR 0046): the app reads the chain's record
// of its own account and its receiver's number as the runtime wrote them
// (features/funnel/vectors.json, runtime/src/tests.rs), and shows the
// notice only from funnel.notice_from senders on.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { at, decodePass, decodeSenders, notice } from "../features/funnel/chain.js";
import { RULES } from "../features/funnel/rules.js";
import { manifest } from "../features/funnel/index.js";
import { FEATURES } from "../features/list.js";
import { hex, fromHex } from "../chain/keys.js";

const here = (p) => new URL(p, import.meta.url);
const vectors = JSON.parse(readFileSync(here("../features/funnel/vectors.json"), "utf8"));
const bytes = (h) => fromHex(h.slice(2));
const named = (name) => vectors.cases.find((c) => c.name === name);

test("the feature is on the list and follows rule namespace funnel", () => {
  assert.ok(FEATURES.includes("funnel"));
  assert.deepEqual(manifest.rules, ["funnel"]);
});

test("the rules the app reads are those of rules/alpha.toml and of the runtime", () => {
  const toml = readFileSync(here("../../rules/alpha.toml"), "utf8");
  const from = Number(toml.match(/\[funnel\.notice_from\]\nvalue = (\d+)/)[1]);
  assert.equal(RULES.noticeFrom, from);
  assert.equal(vectors.noticeFrom, from);
});

test("records and numbers are found where the runtime keeps them and read as it wrote them", () => {
  for (const name of ["passed on", "not passed on"]) {
    const c = named(name);
    assert.equal("0x" + hex(at.pass(bytes(c.account))), c.pass.key);
    const pass = decodePass(bytes(c.pass.bytes));
    const view = { ...c.pass.view, to: c.pass.view.to && c.pass.view.to.slice(2) };
    assert.deepEqual(pass, view);
  }
  const r = named("receiver");
  assert.equal("0x" + hex(at.senders(bytes(r.account))), r.senders.key);
  assert.equal(decodeSenders(bytes(r.senders.bytes)), r.senders.count);
  assert.equal(decodePass(null), null);
  assert.equal(decodeSenders(null), 0);
});

test("a value laid out differently is refused, not guessed", () => {
  const good = bytes(named("passed on").pass.bytes);
  assert.throws(() => decodePass(good.slice(0, -1)), /not the bytes/);
  const badFlag = good.slice();
  badFlag[good.length - 1] = 2;
  assert.throws(() => decodePass(badFlag), /not the bytes/);
  assert.throws(() => decodeSenders(Uint8Array.of(1, 0, 0)), /not the bytes/);
});

test("the notice shows from notice_from senders on, for a payout passed on, until called fine", () => {
  const c = named("passed on");
  const pass = decodePass(bytes(c.pass.bytes));
  const n = vectors.noticeFrom;
  assert.deepEqual(notice(pass, n, n), { others: n - 1, key: `${pass.to}:${pass.at}` });
  assert.equal(notice(pass, n - 1, n), null);
  assert.equal(notice(decodePass(bytes(named("not passed on").pass.bytes)), n, n), null);
  assert.equal(notice(null, n, n), null);
});
