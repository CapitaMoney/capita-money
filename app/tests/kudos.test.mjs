// SPDX-License-Identifier: AGPL-3.0-only
// Kudos (rule 38, task 2.38): a kudos button's link carries the payment code
// and reads back as whom to give to; a kudos payment is written as kudos,
// never as a sale.
import { test } from "node:test";
import assert from "node:assert/strict";
import * as D from "../core/device.js";
import * as L from "../features/wallet/logic.js";
import { WORDS } from "../core/words.js";
import { kudosLink, named } from "../features/kudos/index.js";

const mine = "cd".repeat(32);
function onNetwork(service) {
  const kept = { node: "http://node:9944", service, account: mine, key: { kind: "ed25519" } };
  Object.defineProperty(globalThis, "localStorage", { configurable: true, value: { getItem: () => JSON.stringify(kept), setItem() {}, removeItem() {} } });
  D.load();
}

test("a kudos link leads to the web app and names the account and the name", () => {
  onNetwork("http://service:8787/");
  const link = kudosLink(WORDS.web, D.payCode("Ewa's Blog & Co"));
  assert.ok(link.startsWith(`${WORDS.web}?give=`));
  const u = new URL(link);
  assert.deepEqual(named(u.search, D.readCode), { name: "Ewa's Blog & Co", account: mine, sameService: true });
});

test("no kudos link, a wrong code or an amount-less blank name: nothing or 'Someone'", () => {
  onNetwork("http://service:8787/");
  assert.equal(named("", D.readCode), null);
  assert.equal(named("?node=x", D.readCode), null);
  assert.equal(named(`?give=${encodeURIComponent("capita:link?b=" + "0".repeat(32))}`, D.readCode), null);
  assert.equal(named("?give=https%3A%2F%2Fexample.org", D.readCode), null);
  assert.equal(named(new URL(kudosLink(WORDS.web, D.payCode(""))).search, D.readCode).name, "Someone");
  assert.equal(named(new URL(kudosLink(WORDS.web, D.payCode("x".repeat(200)))).search, D.readCode).name.length, 60);
});

test("a kudos button of another network is told apart", () => {
  onNetwork("http://service:8787/");
  const link = kudosLink(WORDS.web, D.payCode("Ben"));
  onNetwork("http://other:1/");
  assert.equal(named(new URL(link).search, D.readCode).sameService, false);
});

test("kudos in the history say kudos, a plain payment stays a payment", () => {
  let s = L.receive(L.newAccount("Dana", 1), "Anna", 500, 1);
  s = L.send(s, "Ewa", 100, 2, "kudos");
  s = L.send(s, "Ben", 100, 3);
  s = L.send(s, "Cem", 100, 4, "anything else");
  assert.deepEqual(s.history.slice(-3).map((h) => h.kind), ["kudos", "out", "out"]);
  assert.equal(L.describe(s.history.at(-3)), "Kudos to Ewa");
  assert.equal(L.describe({ kind: "kudos" }), "Kudos to someone");
});
