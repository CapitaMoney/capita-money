// SPDX-License-Identifier: AGPL-3.0-only
// The chat feature without its module (ADR 0070): the values it follows are
// those of the rules file, its code passes the scanner as a chat code only,
// and the signed name stays with the account it was made out to. What the
// module does is tested in crates/capita-chat-app, both together by
// tests/phones/chat.mjs.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { DOCUMENT_LEVEL, RULES } from "../features/chat/rules.js";
import { manifest } from "../features/chat/index.js";
import { FEATURES } from "../features/list.js";
import * as D from "../core/device.js";

const toml = readFileSync(new URL("../../rules/alpha.toml", import.meta.url), "utf8");

test("the feature is on the list and follows the values of rules/alpha.toml", () => {
  assert.ok(FEATURES.includes("chat"));
  assert.deepEqual(manifest.rules, ["chat", "ratings"]);
  const { ratings, ...chat } = RULES;
  const rule = (name) => toml.match(new RegExp(`\\[ratings\\.${name}\\]\\nvalue = (.+)`))[1];
  const { on, kinds, periodSecs, openSecs, ...numbers } = ratings;
  assert.equal(String(on), rule("on"));
  assert.deepEqual([...kinds], JSON.parse(rule("kinds")));
  assert.equal(`"${periodSecs / 86400} days"`, rule("period"));
  assert.equal(`"${openSecs / 86400} days"`, rule("open_for"));
  for (const [key, value] of Object.entries(numbers)) {
    assert.equal(value, Number(rule(key.replace(/[A-Z]/g, (c) => `_${c.toLowerCase()}`))), key);
  }
  for (const [key, value] of Object.entries(chat)) {
    const name = key.replace(/[A-Z]/g, (c) => `_${c.toLowerCase()}`);
    assert.equal(value, Number(toml.match(new RegExp(`\\[chat\\.${name}\\]\\nvalue = (\\d+)`))?.[1]), name);
  }
  assert.equal(DOCUMENT_LEVEL, Number(toml.match(/\[verification\.document_level\]\nvalue = (\d+)/)[1]));
});

test("a scanned chat code goes to the chat as it is, no other code does", () => {
  const text = `capita:chat?a=${"a".repeat(64)}&k=${"b".repeat(64)}`;
  assert.deepEqual(D.readCode(text), { what: "chat", text, sameService: true });
  const room = text.replace("chat?", "room?");
  assert.deepEqual(D.readCode(room), { what: "room", text: room, sameService: true });
  assert.equal(D.readCode("https://example.org/chat?a=1"), null);
  assert.notEqual(D.readCode(`capita:pay?a=${"a".repeat(64)}`).what, "chat");
});
