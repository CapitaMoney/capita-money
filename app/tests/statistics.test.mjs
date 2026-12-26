// SPDX-License-Identifier: AGPL-3.0-only
// The statistics page (task 2.16): the app reads the public sums and the
// members by age as the runtime wrote them (features/statistics/vectors.json,
// runtime/src/tests.rs) and shows no group of too few people.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { at, decodeAmount, decodeCount, decodePaidBy, decodeRatings, decodeTotals } from "../features/statistics/chain.js";
import { ageGroups, curve, monthDays, ratingRows, sampleDays } from "../features/statistics/logic.js";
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
  const value = (name) => toml.match(new RegExp(`\\[${name.replaceAll(".", "\\.")}\\]\\nvalue = (.+)`))[1];
  assert.equal(String(RULES.ratings.on), value("ratings.on"));
  assert.equal(`"${RULES.ratings.periodSecs / 86400} days"`, value("ratings.period"));
  assert.deepEqual(RULES.ratings.kinds, JSON.parse(value("ratings.kinds")));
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

test("what was paid for is read as the market counted it", () => {
  assert.equal("0x" + hex(at.salesOn(vectors.salesOn.day)), vectors.salesOn.key);
  assert.equal(decodeAmount(bytes(vectors.salesOn.bytes)), vectors.salesOn.cents);
  assert.equal(decodeAmount(null), 0);
  assert.equal("0x" + hex(at.paidBy()), vectors.paidBy.key);
  assert.deepEqual(decodePaidBy(bytes(vectors.paidBy.bytes)), vectors.paidBy.view);
  assert.deepEqual(decodePaidBy(null), [0, 0, 0]);
  assert.throws(() => decodePaidBy(Uint8Array.of(1)), /not the bytes/);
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

test("the ratings of a month are read as the ledger wrote them", () => {
  assert.equal("0x" + hex(at.ratings(vectors.ratings.month)), vectors.ratings.key);
  assert.deepEqual(decodeRatings(bytes(vectors.ratings.bytes)), vectors.ratings.view);
  assert.equal(decodeRatings(null).after.read, 0);
  assert.throws(() => decodeRatings(Uint8Array.of(1)), /not the bytes/);
});

test("ratings of too few people are not shown, before and after only together", () => {
  const sums = decodeRatings(null);
  const set = (group, raters, read, helpful) => { sums[group] = { raters, read, rated: [helpful, 0, 0, 0, 0, 0, 0, 0] }; };
  set("verified", 10, 400, 100);
  set("unverified", 9, 400, 100);
  set("before", 10, 80, 8);
  set("after", 9, 80, 20);
  const rows = () => Object.fromEntries(ratingRows(sums, ["helpful", "bullying"], RULES).map((r) => [r.group, r.of?.map((o) => o.percent) ?? null]));
  assert.deepEqual(rows(), { verified: [25, 0], unverified: null, before: null, after: null });
  set("after", 10, 80, 20);
  assert.deepEqual(rows(), { verified: [25, 0], unverified: null, before: [10, 0], after: [25, 0] });
  // Nobody is never shown, whatever the rules say.
  assert.equal(ratingRows(decodeRatings(null), [], { smallestGroup: 0 })[0].of, null);
});

test("the month of a day, the days of a curve and its points", () => {
  const day = (iso) => Date.parse(iso) / 86400000;
  assert.deepEqual(monthDays(day("2027-03-03")).days, ["2027-03-01", "2027-03-02", "2027-03-03"].map(day));
  assert.equal(monthDays(day("2027-03-01")).first, day("2027-03-01"));
  const days = sampleDays(day("2027-03-03"));
  assert.equal(days.length, 26);
  assert.equal(days[25], day("2027-03-03"));
  assert.equal(days[25] - days[24], 7);
  assert.deepEqual(sampleDays(8), [1, 8]);
  // from nought, so that a small change looks small
  assert.deepEqual(curve([0, 5, 10], 300, 80), [[0, 80], [150, 40], [300, 0]]);
  assert.deepEqual(curve([0, 0], 300, 80), [[0, 80], [300, 80]]);
});
