// SPDX-License-Identifier: AGPL-3.0-only
// Reports (tasks 2.85, 2.16, 2.97; ADR 0161, 0184, 0196): the values are those
// of rules/alpha.toml, what a report hides, and what becomes of it. Its bytes:
// crates/capita-market/tests/reports.rs; the screens: tests/access/market.mjs.
import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { keysOf, mayReport, rewarded } from "../features/report/report.js";
import { kept } from "../features/report/index.js";
import { RULES } from "../features/report/rules.js";

const read = (p) => readFileSync(new URL(p, import.meta.url), "utf8");
const alpha = (name) => Number(read("../../rules/alpha.toml").match(new RegExp(`\\[safety\\.${name}\\]\\nvalue = (\\d+)`))[1]);

test("the values are those of rules/alpha.toml", () => {
  assert.deepEqual(RULES, { chars: alpha("report_chars"), perDay: alpha("reports_per_day"), days: alpha("report_days"), works: false });
  assert.match(read("../../rules/alpha.toml"), /\[goods\.reports\]\nvalue = false/);
});

test("what a report hides", () => {
  const a = "0a".repeat(32), b = "0b".repeat(32), none = "00".repeat(32);
  assert.deepEqual(keysOf({ kind: "offer", seller: a, id: b }), [`offer:${a}/${b}`]);
  assert.deepEqual(keysOf({ kind: "person", account: a, phone: b }), [`person:${b}`, `person:${a}`]);
  assert.deepEqual(keysOf({ kind: "person", account: none, phone: b }), [`person:${b}`]);
  assert.deepEqual(keysOf({ kind: "room", room: a }), [`room:${a}`]);
  assert.deepEqual(keysOf({ kind: "message", id: a, phone: b }), [`message:${a}`]);
});

test("so many a day and no more", () => {
  const day = 86400 * 20_000;
  const book = Array.from({ length: RULES.perDay }, (_, i) => ({ at: day + i }));
  assert.ok(!mayReport(book, day + 100));
  assert.ok(mayReport(book.slice(1), day + 100));
  assert.ok(mayReport(book, day + 86400));
});

test("a kept book that is broken hides nothing", () => {
  assert.deepEqual(kept({ get: () => "{" }), []);
  assert.deepEqual(kept({ get: () => null }), []);
});

test("what a finder got is counted from what is still to come", () => {
  const start = { left: null, paid: 0 };
  let r = rewarded(start, { left: 256, full: false });
  assert.deepEqual(r, { left: 256, paid: 0 });
  r = rewarded(r, { left: 100, full: false });
  assert.deepEqual(r, { left: 100, paid: 156 });
  assert.deepEqual(rewarded(r, { left: null, full: false }), { left: 0, paid: 256 });
  // Others found more of this seller: whether the rest was paid is not known, so nobody says so.
  assert.deepEqual(rewarded(r, { left: null, full: true }), { left: 0, paid: 156 });
  // Never seen waiting: nothing is claimed.
  assert.deepEqual(rewarded(start, { left: null, full: false }), { left: 0, paid: 0 });
});
