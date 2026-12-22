// SPDX-License-Identifier: AGPL-3.0-only
// The statistics page (task 2.16): the app reads the public sums and the
// members by age as the runtime wrote them (features/statistics/vectors.json,
// runtime/src/tests.rs) and shows no group of too few people.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { at, decodeCount, decodeTotals } from "../features/statistics/chain.js";
import { ageGroups } from "../features/statistics/logic.js";
import { RULES } from "../features/statistics/rules.js";
import { hex, fromHex } from "../chain/keys.js";

const here = (p) => new URL(p, import.meta.url);
const vectors = JSON.parse(readFileSync(here("../features/statistics/vectors.json"), "utf8"));
const bytes = (h) => fromHex(h.slice(2));

test("the rules the page reads are those of rules/alpha.toml", () => {
  const toml = readFileSync(here("../../rules/alpha.toml"), "utf8");
  const dial = (name) => Number(toml.match(new RegExp(`\\[${name.replaceAll(".", "\\.")}\\]\\nvalue = (\\d+)`))[1]);
  assert.equal(RULES.smallestGroup, dial("statistics.smallest_group"));
  assert.equal(RULES.workingFromAge, dial("issuance.age_group.working_from_age"));
  assert.equal(RULES.pensionFromAge, dial("issuance.age_group.pension_from_age"));
});

test("sums and ages are found where the runtime keeps them and read as it wrote them", () => {
  assert.equal("0x" + hex(at.totals()), vectors.totals.key);
  assert.deepEqual(decodeTotals(bytes(vectors.totals.bytes)), vectors.totals.view);
  assert.equal("0x" + hex(at.ofAge(vectors.ofAge.age)), vectors.ofAge.key);
  assert.equal(decodeCount(bytes(vectors.ofAge.bytes)), vectors.ofAge.count);
  assert.equal(decodeTotals(null).issuedCents, 0);
  assert.equal(decodeCount(null), 0);
  assert.throws(() => decodeTotals(bytes(vectors.totals.bytes).slice(1)), /not the bytes/);
  assert.throws(() => decodeCount(Uint8Array.of(1, 2)), /not the bytes/);
});

test("a group of too few people is not shown, nor one that gives it away", () => {
  const people = (kids, working, pension) => {
    const counts = new Array(123).fill(0);
    counts[17] = kids; counts[18] = working; counts[65] = pension;
    return ageGroups(counts, RULES).map((g) => g.people);
  };
  assert.deepEqual(people(10, 70, 20), [10, 70, 20]);
  // One hidden alone could be worked out from the total: the next goes too.
  assert.deepEqual(people(9, 70, 20), [null, 70, null]);
  assert.deepEqual(people(0, 70, 20), [null, 70, null]);
  // Two hidden with seven people together: a small group again.
  assert.deepEqual(people(3, 70, 4), [null, null, null]);
  assert.deepEqual(people(6, 70, 7), [null, 70, null]);
  assert.deepEqual(people(3, 9, 4), [null, null, null]);
  assert.deepEqual(people(0, 0, 0), [null, null, null]);
  assert.deepEqual(ageGroups([...new Array(18).fill(1), 82], { ...RULES, pensionFromAge: 19 }).map((g) => g.percent), [null, 82, null]);
});
