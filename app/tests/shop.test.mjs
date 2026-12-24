// SPDX-License-Identifier: AGPL-3.0-only
// Paying a shop's order (task 2.63, ADR 0091): the code of the shop's page is
// read or refused, what counts is read from the ledger, and each side is
// offered only the steps the ledger would take.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import * as D from "../core/device.js";
import * as M from "../chain/market.js";
import * as C from "../chain/calls.js";
import { fromHex, hex } from "../chain/keys.js";
import { WORDS } from "../core/words.js";
import { RULES } from "../features/shop/rules.js";
import { ACTS, choices, look, payment, reason, tried } from "../features/shop/order.js";
import { FEATURES } from "../features/list.js";

const read = (p) => readFileSync(new URL(p, import.meta.url), "utf8");
const toml = read("../../rules/alpha.toml");
const vectors = JSON.parse(read("./market-vectors.json"));
const states = JSON.parse(read("./state-vectors.json"));
const bytes = (text) => fromHex(text.replace(/^0x/, ""));
const [ME, SHOP, OTHER, ORDER, ITEM] = ["0a", "0b", "0c", "0d", "0e"].map((b) => b.repeat(32));
const text = `capita:order?a=${SHOP}&o=${ORDER}&i=${ITEM}&c=1250&d=shipping&n=${encodeURIComponent("Ewa’s Laden")}&r=1042&s=${encodeURIComponent("http://service:8787/")}`;

test("the rules are those of rules/alpha.toml", () => {
  assert.ok(FEATURES.includes("shop"));
  const value = (name) => toml.match(new RegExp(`\\n\\[${name.replaceAll(".", "\\.")}\\]\\nvalue = (.+)\\n`))[1];
  assert.equal(String(RULES.open), value("market.open"));
  assert.equal(`"${RULES.sendWithinDays} days"`, value("market.escrow.send_within"));
  assert.equal(`"${RULES.releaseDays.digital} days"`, value("market.escrow.release_digital"));
  assert.equal(`"${RULES.releaseDays.shipping} days"`, value("market.escrow.release_shipping"));
});

test("the code of an order is read, as text and as a link; anything incomplete is none", () => {
  const kept = { node: "http://node:9944", service: "http://service:8787/", account: ME, key: { kind: "ed25519" } };
  Object.defineProperty(globalThis, "localStorage", { configurable: true, value: { getItem: () => JSON.stringify(kept), setItem() {}, removeItem() {} } });
  D.load();
  const code = D.readCode(text);
  assert.deepEqual(code, { what: "order", text, account: SHOP, order: ORDER, item: ITEM, cents: 1250, delivery: "shipping", sameService: true, name: "Ewa’s Laden", ref: "1042" });
  assert.deepEqual(D.readCode(`${WORDS.web}?order=${encodeURIComponent(text)}`), code);
  assert.equal(D.readCode(`https://example.org/?order=${encodeURIComponent(text)}`), null);
  assert.equal(D.readCode(WORDS.web), null);
  assert.equal(D.readCode(text.replace("service%3A8787", "other")).sameService, false);
  for (const [from, to] of [["c=1250", "c=0"], ["c=1250", "c=12.5"], ["c=1250", "c=-3"], ["d=shipping", "d=drone"], [`o=${ORDER}`, "o=12"], [`i=${ITEM}`, "i="], [`a=${SHOP}`, `a=${SHOP}00`]]) {
    assert.equal(D.readCode(text.replace(from, to)), null, to);
  }
  assert.equal(hex(payment(code)), hex(M.buy({ seller: fromHex(SHOP), item: fromHex(ITEM), order: fromHex(ORDER), amount: 1250, delivery: "shipping" })));
});

const code = { what: "order", account: SHOP, order: ORDER, item: ITEM, cents: 1250, delivery: "shipping", name: "", ref: "" };
const verified = bytes(states.accounts.find((a) => { const s = C.decodeAccount(bytes(a.account.bytes)); return s.status === "active" && s.person && s.level > 0; }).account.bytes);
function ledger(entries) {
  const state = new Map(entries.map(([k, v]) => [hex(k), v]));
  return { account: () => fromHex(ME), read: async (k) => state.get(hex(k)) ?? null };
}
const bought = (buyer, stage = "waiting", seller = SHOP) => {
  const b = bytes(vectors.purchases[0]);
  b.set(fromHex(buyer), 0); b.set(fromHex(seller), 32);
  b[137] = M.STAGES.indexOf(stage);
  return b;
};
const seven = Uint8Array.of(7, 0, 0, 0, 0, 0, 0, 0);

test("where an order stands is the ledger's word", async () => {
  const at = M.at.order(fromHex(SHOP), fromHex(ORDER)), sale = M.at.purchase(7);
  const open = [M.at.open(), Uint8Array.of(1)], shop = [C.at.capitaAccount(fromHex(SHOP)), verified];
  assert.deepEqual(await look(ledger([]), code), { role: "closed", sale: null });
  assert.equal((await look(ledger([open]), code)).role, "unknown");
  assert.equal((await look(ledger([open, shop]), code)).role, "pay");
  assert.equal((await look(ledger([[M.at.open(), Uint8Array.of(0)], shop]), code)).role, "closed");
  const mine = await look(ledger([[at, seven], [sale, bought(ME)]]), code);
  assert.deepEqual([mine.role, mine.sale.number, mine.sale.stage], ["buyer", 7, "waiting"]);
  assert.equal((await look(ledger([[at, seven], [sale, bought(OTHER)]]), code)).role, "taken");
  assert.equal((await look(ledger([]), { ...code, account: ME })).role, "seller");
  // A shop whose account moved to a new key is still a shop.
  const next = fromHex("1a".repeat(32));
  assert.equal((await look(ledger([open, [C.at.movedTo(fromHex(SHOP)), next], [C.at.capitaAccount(next), verified]]), code)).role, "pay");
  // The shop's owner and the buyer have new keys since: the first ones count.
  const old = fromHex("0f".repeat(32));
  const moved = ledger([[M.at.first(fromHex(ME)), old], [M.at.first(fromHex(SHOP)), old], [M.at.order(old, fromHex(ORDER)), seven], [sale, bought(OTHER)]]);
  assert.deepEqual([(await look(moved, code)).role, (await look(moved, code)).sale.number], ["seller", 7]);
  const buyer = ledger([[M.at.first(fromHex(ME)), old], [M.at.first(fromHex(OTHER)), old], [at, seven], [sale, bought(OTHER)]]);
  assert.equal((await look(buyer, code)).role, "buyer");
});

test("an order that was paid once is never offered for payment again", async () => {
  const open = [M.at.open(), Uint8Array.of(1)], shop = [C.at.capitaAccount(fromHex(SHOP)), verified], known = { role: "buyer", number: 7, stage: "waiting" };
  // Given back: the ledger has the sale, but the number of the order is free.
  const back = bought(ME, "refunded");
  back.set(fromHex(ORDER), 96);
  const gone = await look(ledger([open, shop, [M.at.purchase(7), back]]), code, known);
  assert.deepEqual([gone.role, gone.sale.stage], ["buyer", "refunded"]);
  assert.deepEqual(choices(gone.role, gone.sale, 0), []);
  // A month later the ledger has forgotten the sale.
  assert.deepEqual(await look(ledger([open, shop]), code, { ...known, stage: "paid" }), { role: "over", sale: null, stage: "paid" });
  assert.equal((await look(ledger([open, shop, [M.at.purchase(7), bought(OTHER)]]), code, known)).role, "over");
});

test("a payment without an answer is looked up for a day, and found", async () => {
  const at = M.at.order(fromHex(SHOP), fromHex(ORDER)), open = { role: "buyer", number: null, tried: 1000 };
  assert.deepEqual(tried({ [ORDER]: open, [ITEM]: { role: "buyer", number: 0, stage: "waiting" } }, 2000), [ORDER]);
  assert.deepEqual(tried({ [ORDER]: open }, 1000 + 86400), []);
  assert.equal((await look(ledger([[at, seven], [M.at.purchase(7), bought(ME)]]), code, open)).sale.number, 7);
  const shop = [[M.at.open(), Uint8Array.of(1)], [C.at.capitaAccount(fromHex(SHOP)), verified]];
  assert.equal((await look(ledger(shop), code, open)).role, "pay");
});

test("each side is offered what the ledger would do now, and no more", () => {
  const T0 = 1_800_000_000, DAY = 86400;
  const sale = (stage, delivery = "shipping") => ({ stage, delivery, bought: T0 });
  assert.deepEqual(choices("buyer", sale("waiting"), T0 + DAY), ["received"]);
  assert.deepEqual(choices("buyer", sale("waiting"), T0 + 7 * DAY), ["received", "cancel"]);
  assert.deepEqual(choices("buyer", sale("sent"), T0), ["received", "complain"]);
  assert.deepEqual(choices("buyer", sale("complained"), T0), ["received"]);
  assert.deepEqual(choices("seller", sale("waiting"), T0), ["sent", "giveBack"]);
  assert.deepEqual(choices("seller", sale("waiting", "pick-up"), T0), ["giveBack"]);
  assert.deepEqual(choices("seller", sale("complained"), T0), ["giveBack"]);
  for (const stage of ["accepted", "paid", "refunded"]) for (const role of ["buyer", "seller"]) assert.deepEqual(choices(role, sale(stage), T0), []);
  // The ledger could not pay for months and rests: the seller may ask again.
  const due = { ...sale("accepted"), due: T0 };
  assert.deepEqual(choices("seller", due, T0 + DAY), []);
  assert.deepEqual(choices("seller", due, T0 + 3 * DAY), ["ask"]);
  assert.deepEqual(choices("buyer", due, T0 + 3 * DAY), []);
  assert.deepEqual(choices("taken", sale("sent"), T0), []);
  assert.deepEqual(choices("seller", null, T0), []);
  for (const { done } of Object.values(ACTS)) for (const s of done) assert.ok(M.STAGES.includes(s));
});

test("a complaint puts only the hash of its words on the ledger", async () => {
  const r = await reason("Es ist zerbrochen");
  assert.equal(r.length, 32);
  assert.equal(hex(ACTS.complain.call(7, r)).slice(-64), hex(r));
});
