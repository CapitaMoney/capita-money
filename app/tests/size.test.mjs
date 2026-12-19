// SPDX-License-Identifier: AGPL-3.0-only
// The size report (scripts/size.mjs, task 2.43): which module a file is,
// what the shell holds, how sums add up.
import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { moduleOf, shellOf, measure, SHELL_BUDGET } from "../scripts/size.mjs";

test("each shipped path belongs to one module", () => {
  assert.equal(moduleOf("features/voting/ballot.wasm"), "feature voting");
  assert.equal(moduleOf("features/list.js"), "core");
  assert.equal(moduleOf("core/index.js"), "core");
  assert.equal(moduleOf("chain/light.js"), "core");
  assert.equal(moduleOf("vendor/smoldot/index-browser.js"), "light client");
  assert.equal(moduleOf("vendor/jsQR.js"), "core");
  assert.equal(moduleOf("design/fonts/Manrope-Variable.woff2"), "look");
  assert.equal(moduleOf("native/ondevice.js"), "phone (native)");
});

test("the shell is what sw.js caches at install; the rest comes on demand", () => {
  const shell = shellOf(readFileSync(new URL("../sw.js", import.meta.url), "utf8"));
  assert.ok(shell.has("core/index.js") && shell.has("features/wallet/index.js"));
  assert.ok(!shell.has("./"), "the page itself is index.html");
  assert.ok(!shell.has("features/voting/ballot.wasm"), "the ballot module loads when a vote is made");
  const sums = measure([
    { path: "core/a.js", bytes: Buffer.from("x".repeat(1000)) },
    { path: "features/voting/ballot.wasm", bytes: Buffer.from("y".repeat(500)) },
  ], new Set(["core/a.js"]));
  assert.equal(sums.core.shell[0], 1000);
  assert.ok(sums.core.shell[1] > 0 && sums.core.shell[1] < 1000, "gzip");
  assert.deepEqual(sums["feature voting"].shell, [0, 0]);
  assert.equal(sums["feature voting"].demand[0], 500);
  assert.ok(SHELL_BUDGET >= 500_000);
});
