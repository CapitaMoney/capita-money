// SPDX-License-Identifier: AGPL-3.0-only
// The table of costs in ADR 0190 is what tools/market-costs/costs.mjs says.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { USE, costs, table } from "../../tools/market-costs/costs.mjs";

test("the table in the decision is the one the script makes", () => {
  const written = readFileSync(new URL("../../docs/adr/0190-dress-rehearsal.md", import.meta.url), "utf8");
  assert.ok(written.includes(table([100, 1_000, 10_000].map((n) => costs(n)))), "run tools/market-costs/costs.mjs and put its table into ADR 0190");
});

test("more listening costs more traffic, nothing else", () => {
  const [few, many] = [1, 10].map((hours) => costs(1_000, { ...USE, hours }));
  assert.equal(many.down.listening, 10 * few.down.listening);
  assert.deepEqual([many.disk, many.ledger, many.phone], [few.disk, few.ledger, few.phone]);
});
