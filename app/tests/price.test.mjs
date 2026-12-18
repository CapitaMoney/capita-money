// SPDX-License-Identifier: AGPL-3.0-only
// The price recommendation (rule 2): the arithmetic, the daily rates and the
// shipped table of price levels.
import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import * as P from "../features/wallet/price.js";

const table = { world: 1, countries: { US: ["USD", 1, 1, 2025], DE: ["EUR", 0.8, 0.9, 2025], IN: ["INR", 0.25, 80, 2025] } };
const today = { usd: { usd: 1, eur: 0.9, inr: 80 } };

test("a price becomes Capita by price level and today's rate", () => {
  assert.equal(P.toCapita(P.level(table, today, "US"), 1000), 1000);
  assert.equal(P.toCapita(P.level(table, today, "DE"), 720), 1000); // 7.20 € → 10.00
  assert.equal(P.toCapita(P.level(table, today, "IN"), 20000), 1000); // ₹200 → 10.00
});

test("the buyer's grey figure is the way back, in the buyer's own money", () => {
  assert.equal(P.toLocal(P.level(table, today, "IN"), 1000), 20000);
  assert.equal(P.toLocal(P.level(table, today, "DE"), 1000), 720);
});

test("no recommendation without a country, a rate, or with a rate far off the data year", () => {
  assert.equal(P.level(table, today, ""), null);
  assert.equal(P.level(table, null, "DE"), null);
  assert.equal(P.level(table, { usd: {} }, "DE"), null);
  assert.equal(P.level(table, { usd: { inr: 800 } }, "IN"), null);
});

test("the yardstick is the world's average price level, not the US's", () => {
  const half = { ...table, world: 0.5 };
  assert.equal(P.toCapita(P.level(half, today, "US"), 1000), 500);
  assert.equal(P.toLocal(P.level(half, today, "US"), 500), 1000);
});

test("prices are read with a point or a comma, and large ones too", () => {
  assert.equal(P.parsePrice("12,5"), 1250);
  assert.equal(P.parsePrice("2500000"), 250000000);
  assert.equal(P.parsePrice("-1"), null);
  assert.equal(P.parsePrice(""), null);
});

test("rates: read once a day; offline an old table serves for a week, then none", async () => {
  const box = new Map();
  const store = { get: (k) => box.get(k) ?? null, set: (k, v) => box.set(k, v) };
  let reads = 0;
  const up = async () => { reads += 1; return { ok: true, json: async () => ({ usd: { eur: 0.9 } }) }; };
  const down = async () => { throw new Error("offline"); };
  const day = 86400000;
  assert.equal(await P.rates(store, 0, down), null);
  assert.equal((await P.rates(store, day, up)).usd.eur, 0.9);
  await P.rates(store, day + 1000, up);
  assert.equal(reads, 1);
  assert.equal((await P.rates(store, 3 * day, down)).usd.eur, 0.9);
  assert.equal(await P.rates(store, 9 * day, down), null);
});

test("the shipped table: countries with currency, ratio, rate and year", () => {
  const { world, countries } = JSON.parse(readFileSync(new URL("../features/wallet/prices.json", import.meta.url)));
  assert.ok(Object.keys(countries).length > 150);
  for (const [cc, [currency, ratio, official, year]] of Object.entries(countries)) {
    assert.match(cc, /^[A-Z]{2}$/);
    assert.match(currency, /^[A-Z]{3}$/);
    assert.ok(ratio >= 0.05 && ratio <= 2 && official > 0 && year >= 2019, cc);
  }
  assert.equal(countries.US[1], 1);
  assert.ok(world > 0.2 && world < 1);
});

test("the yardstick is the median person's price level, not an average", () => {
  // 3 people at 0.2, 2 at 0.5, 1 at 2.0: the 3rd of 6 lives at 0.2 (the average would be 0.6)
  assert.equal(P.medianLevel([[2.0, 1], [0.5, 2], [0.2, 3]]), 0.2);
  assert.equal(P.medianLevel([[0.2, 1], [0.5, 2], [2.0, 1]]), 0.5);
  assert.equal(P.medianLevel([[0.3, 0], [0.4, 5]]), 0.4); // nobody counted: no weight
  assert.equal(P.medianLevel([]), null);
});

test("until the person says, the phone's language tells where they live", () => {
  const known = { countries: { DE: ["EUR"], IN: ["INR"], US: ["USD"] } };
  assert.equal(P.guessCountry(known, ["de-DE", "en"]), "DE");
  assert.equal(P.guessCountry(known, ["hi"]), "IN"); // a language alone: its likely region
  assert.equal(P.guessCountry(known, ["xx-ZZ", "en-US"]), "US");
  assert.equal(P.guessCountry(known, ["fr-FR"]), ""); // not in the table
  assert.equal(P.guessCountry(known, ["not a tag!"]), "");
});
