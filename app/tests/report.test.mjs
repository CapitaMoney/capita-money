// SPDX-License-Identifier: AGPL-3.0-only
// The report note (tasks 2.85, 2.16; ADR 0161, 0184): its bytes are those of
// `capita_market::report::Report` (both sides check report-vectors.json), its
// values those of rules/alpha.toml, and what it hides. The screens:
// tests/access/market.mjs.
import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { CAUSES, QUOTE_CHARS, body, challenge, clean, note } from "../features/report/note.js";
import { keysOf, mayReport } from "../features/report/report.js";
import { kept } from "../features/report/index.js";
import { RULES } from "../features/report/rules.js";
import { fromHex, hex } from "../chain/keys.js";

const read = (p) => readFileSync(new URL(p, import.meta.url), "utf8");
const VECTORS = JSON.parse(read("report-vectors.json"));
const alpha = (name) => Number(read("../../rules/alpha.toml").match(new RegExp(`\\[safety\\.${name}\\]\\nvalue = (\\d+)`))[1]);
const of = (v) => ({ about: v.about, cause: v.cause, words: v.words, at: v.at, by: v.by, signer: fromHex(v.signer) });

test("the values are those of rules/alpha.toml", () => {
  assert.deepEqual(RULES, { chars: alpha("report_chars"), perDay: alpha("reports_per_day") });
});

test("the bytes are the ones the Rust side reads", () => {
  assert.deepEqual(VECTORS.map((v) => v.about.kind), ["offer", "person", "room", "message"]);
  for (const v of VECTORS) {
    const bytes = body(of(v));
    assert.equal(hex(bytes), v.body, v.about.kind);
    assert.equal(hex(challenge(bytes, VECTORS[0].audience)), v.challenge, v.about.kind);
    // The proof goes after it, with its length.
    assert.equal(note(bytes, { kind: "ed25519", signature: new Uint8Array(64) }), `${v.body}4100${"00".repeat(65)}`);
  }
});

test("another chain signs something else; a cause or a thing that is none is refused", () => {
  const bytes = body(of(VECTORS[0]));
  assert.notEqual(hex(challenge(bytes, "22".repeat(32))), VECTORS[0].challenge);
  assert.throws(() => body({ ...of(VECTORS[0]), cause: "constructor" }), /cause/);
  assert.throws(() => body({ ...of(VECTORS[0]), about: { kind: "cellar" } }), /about/);
  assert.throws(() => body({ ...of(VECTORS[0]), about: { kind: "room", room: "01", title: "" } }), /32 bytes/);
  assert.equal(new Set(Object.values(CAUSES)).size, Object.keys(CAUSES).length);
});

test("words lose what turns the writing round, and are cut", () => {
  assert.equal(clean(" a\u202eb\r\nc\u0007 ", 100), "a b\nc");
  assert.equal(clean("x".repeat(QUOTE_CHARS + 5), QUOTE_CHARS).length, QUOTE_CHARS);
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
